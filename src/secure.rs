//! Encryption at rest.
//!
//! A random master key is generated at first start. It is only ever stored wrapped by Windows DPAPI,
//! which ties it to this Windows account, so copying Lokalschrift's folder elsewhere reveals nothing.
//! Separate keys for the database and for audio are derived from it.
//!
//! Audio is stored as authenticated blocks, each sealed by itself, so a crash loses only the block
//! being written. Each seal also covers the block's number and which track of which meeting it
//! belongs to, so blocks can't be reordered and files can't be swapped unnoticed. A properly closed
//! file ends in a sealed final marker, so a cut-off end can be told apart. Crash recovery accepts
//! one; anything known to have closed properly can demand the marker.
//!
//! These formats match the earlier Python versions of Lokalschrift, so existing data stays readable.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use anyhow::{Context, Result, anyhow};
use hkdf::Hkdf;
use sha2::Sha256;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const KEY_FILE: &str = "key.dpapi";
/// The database in the data folder. Existing data depends on this name, so it never changes.
pub const DATABASE_FILE: &str = "fova.db";
pub const DATABASE_HEADER: &[u8] = b"SQLite format 3\0";
pub const AUDIO_MAGIC: &[u8] = b"FOVAAUD1";
/// About a second of 16 kHz 16-bit audio: the most a crash can lose from a recording.
pub const AUDIO_BLOCK_BYTES: usize = 32_000;
const DPAPI_ENTROPY: &[u8] = b"fova master key v1";
const FINAL: &[u8] = b"final";

/// The master key can't be read, so encrypted data can't be opened.
#[derive(Debug)]
pub struct KeyUnavailable(pub String);

impl std::fmt::Display for KeyUnavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for KeyUnavailable {}

/// An audio file failed authentication somewhere other than a cut-off end.
#[derive(Debug)]
pub struct AudioCorrupted(pub String);

impl std::fmt::Display for AudioCorrupted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for AudioCorrupted {}

// Windows DPAPI

mod dpapi {
    use super::DPAPI_ENTROPY;
    use anyhow::{Result, bail};
    use windows_sys::Win32::Foundation::{GetLastError, LocalFree};
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };

    fn blob(data: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB {
            cbData: data.len() as u32,
            pbData: data.as_ptr().cast_mut(),
        }
    }

    fn take(output: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        // SAFETY: on success, Windows returned this buffer for us to copy and free.
        unsafe {
            let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            LocalFree(output.pbData.cast());
            bytes
        }
    }

    pub fn protect(data: &[u8]) -> Result<Vec<u8>> {
        let (source, entropy) = (blob(data), blob(DPAPI_ENTROPY));
        let mut output = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        let description: Vec<u16> = "fova\0".encode_utf16().collect();
        // SAFETY: all pointers are valid for the duration of the call.
        let ok = unsafe {
            CryptProtectData(
                &source,
                description.as_ptr(),
                &entropy,
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            bail!("CryptProtectData ist fehlgeschlagen (Fehler {})", unsafe {
                GetLastError()
            });
        }
        Ok(take(output))
    }

    pub fn unprotect(data: &[u8]) -> Result<Vec<u8>> {
        let (source, entropy) = (blob(data), blob(DPAPI_ENTROPY));
        let mut output = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: std::ptr::null_mut(),
        };
        // SAFETY: all pointers are valid for the duration of the call.
        let ok = unsafe {
            CryptUnprotectData(
                &source,
                std::ptr::null_mut(),
                &entropy,
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            bail!(
                "CryptUnprotectData ist fehlgeschlagen (Fehler {})",
                unsafe { GetLastError() }
            );
        }
        Ok(take(output))
    }
}

pub use dpapi::{protect, unprotect};

// Keys

#[derive(Clone, PartialEq, Eq)]
pub struct Keys {
    pub database: [u8; 32],
    pub audio: [u8; 32],
}

/// The keys a master key stands for, such as one from a backup.
pub fn keys_from_master(master: &[u8]) -> Keys {
    Keys {
        database: derive(master, "database"),
        audio: derive(master, "audio"),
    }
}

/// The master key itself, unwrapped, for putting into a backup.
pub fn read_master(data_dir: &Path) -> Result<Vec<u8>> {
    let path = data_dir.join(KEY_FILE);
    unprotect(&fs::read(&path)?).map_err(|_| {
        KeyUnavailable(format!(
            "{} lässt sich mit diesem Windows-Konto nicht entsperren.",
            path.display()
        ))
        .into()
    })
}

fn derive(master: &[u8], purpose: &str) -> [u8; 32] {
    let mut output = [0u8; 32];
    Hkdf::<Sha256>::new(None, master)
        .expand(format!("fova {purpose}").as_bytes(), &mut output)
        .expect("32 bytes is a valid HKDF length");
    output
}

pub fn is_plain_database(path: &Path) -> bool {
    use std::io::Read;
    let mut header = [0u8; 16];
    File::open(path)
        .and_then(|mut f| f.read_exact(&mut header))
        .is_ok()
        && header == DATABASE_HEADER
}

fn any_encrypted_audio(data_dir: &Path) -> bool {
    tracks(&data_dir.join("meetings"), "enc")
        .into_iter()
        .next()
        .is_some()
}

/// Files with this extension directly inside each meeting's folder, in a stable order.
pub(crate) fn tracks(meetings_dir: &Path, extension: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let Ok(meetings) = fs::read_dir(meetings_dir) else {
        return found;
    };
    for meeting in meetings.flatten() {
        let Ok(files) = fs::read_dir(meeting.path()) else {
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(extension))
            {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

fn has_encrypted_data(data_dir: &Path) -> bool {
    let database = data_dir.join(DATABASE_FILE);
    let has_size = fs::metadata(&database)
        .map(|m| m.len() > 0)
        .unwrap_or(false);
    (has_size && !is_plain_database(&database))
        || database.with_extension("encrypting").exists()
        || any_encrypted_audio(data_dir)
}

/// Read the master key, generating it on first start.
pub fn load_keys(data_dir: &Path) -> Result<Keys> {
    let path = data_dir.join(KEY_FILE);
    let master = if path.exists() {
        unprotect(&fs::read(&path)?).map_err(|_| {
            KeyUnavailable(format!(
                "{} lässt sich mit diesem Windows-Konto nicht entsperren, vorhandene Daten können also nicht gelesen werden.",
                path.display()
            ))
        })?
    } else {
        // A new key would make existing data unreadable and hide that the old key went missing.
        if has_encrypted_data(data_dir) {
            return Err(KeyUnavailable(format!(
                "{} fehlt, vorhandene verschlüsselte Daten können also nicht gelesen werden.",
                path.display()
            ))
            .into());
        }
        let mut master = vec![0u8; 32];
        getrandom::fill(&mut master).map_err(|e| anyhow!("keine sicheren Zufallszahlen: {e}"))?;
        let partial = path.with_extension("partial");
        fs::write(&partial, protect(&master)?)?;
        fs::rename(&partial, &path)?;
        crate::log::info("generated a new master key");
        master
    };
    Ok(keys_from_master(&master))
}

/// Overwrite a file's contents before it goes away. Best effort: SSDs may keep old copies.
fn wipe(path: &Path) -> std::io::Result<()> {
    let size = fs::metadata(path)?.len();
    let mut file = fs::OpenOptions::new().write(true).open(path)?;
    let zeros = vec![0u8; 1 << 20];
    let mut left = size;
    while left > 0 {
        let step = left.min(zeros.len() as u64) as usize;
        file.write_all(&zeros[..step])?;
        left -= step as u64;
    }
    file.sync_all()
}

/// Wipe and delete a leftover. If that fails the data is safe, and the next start tries again.
pub fn remove_plaintext(path: &Path) {
    if wipe(path).and_then(|()| fs::remove_file(path)).is_err() {
        crate::log::warn(&format!(
            "couldn't remove a plaintext leftover yet: {}",
            path.file_name()
                .map(|n| n.to_string_lossy())
                .unwrap_or_default()
        ));
    }
}

// Audio

fn track_id(path: &Path) -> Vec<u8> {
    let parent = path
        .parent()
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    let stem = path
        .file_stem()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    format!("{parent}/{stem}").into_bytes()
}

fn cipher(key: &[u8; 32]) -> Aes256Gcm {
    Aes256Gcm::new(&Key::<Aes256Gcm>::from(*key))
}

fn associated(track: &[u8], nonce: &[u8], final_block: bool) -> Vec<u8> {
    let mut data = Vec::with_capacity(AUDIO_MAGIC.len() + track.len() + nonce.len() + FINAL.len());
    data.extend_from_slice(AUDIO_MAGIC);
    data.extend_from_slice(track);
    data.extend_from_slice(nonce);
    if final_block {
        data.extend_from_slice(FINAL);
    }
    data
}

/// Appends 16-bit PCM to an encrypted audio file.
pub struct AudioWriter {
    cipher: Aes256Gcm,
    file_id: [u8; 8],
    track: Vec<u8>,
    index: u32,
    buffer: Vec<u8>,
    file: Option<File>,
}

impl AudioWriter {
    pub fn create(path: &Path, key: &[u8; 32]) -> Result<Self> {
        let mut file_id = [0u8; 8];
        getrandom::fill(&mut file_id).map_err(|e| anyhow!("keine sicheren Zufallszahlen: {e}"))?;
        let mut file = File::create(path)
            .with_context(|| format!("{} konnte nicht angelegt werden", path.display()))?;
        file.write_all(AUDIO_MAGIC)?;
        file.write_all(&file_id)?;
        file.flush()?;
        Ok(AudioWriter {
            cipher: cipher(key),
            file_id,
            track: track_id(path),
            index: 0,
            buffer: Vec::new(),
            file: Some(file),
        })
    }

    pub fn write_pcm(&mut self, pcm: &[u8]) -> Result<()> {
        self.buffer.extend_from_slice(pcm);
        while self.buffer.len() >= AUDIO_BLOCK_BYTES {
            let rest = self.buffer.split_off(AUDIO_BLOCK_BYTES);
            let block = std::mem::replace(&mut self.buffer, rest);
            self.seal(&block, false)?;
        }
        Ok(())
    }

    pub fn write_samples(&mut self, samples: &[f32]) -> Result<()> {
        let mut pcm = Vec::with_capacity(samples.len() * 2);
        for &sample in samples {
            let value = (sample.clamp(-1.0, 1.0) * 32767.0) as i16;
            pcm.extend_from_slice(&value.to_le_bytes());
        }
        self.write_pcm(&pcm)
    }

    fn seal(&mut self, block: &[u8], final_block: bool) -> Result<()> {
        let mut nonce = [0u8; 12];
        nonce[..8].copy_from_slice(&self.file_id);
        nonce[8..].copy_from_slice(&self.index.to_le_bytes());
        let aad = associated(&self.track, &nonce, final_block);
        let sealed = self
            .cipher
            .encrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: block,
                    aad: &aad,
                },
            )
            .map_err(|_| anyhow!("das Audio konnte nicht verschlüsselt werden"))?;
        let file = self
            .file
            .as_mut()
            .context("die Audiodatei ist geschlossen")?;
        file.write_all(&(sealed.len() as u32).to_le_bytes())?;
        file.write_all(&sealed)?;
        file.flush()?;
        self.index += 1;
        Ok(())
    }

    pub fn close(&mut self) -> Result<()> {
        if self.file.is_none() {
            return Ok(());
        }
        if !self.buffer.is_empty() {
            let block = std::mem::take(&mut self.buffer);
            self.seal(&block, false)?;
        }
        self.seal(&[], true)?;
        // A recording is only called complete once its end marker is on the disk, not just in the
        // cache, or a power cut right after stopping would make it look tampered with.
        if let Some(file) = self.file.take() {
            file.sync_all()?;
        }
        Ok(())
    }
}

/// Read an encrypted audio file as float samples. A missing file reads as empty.
///
/// A cut-off end is accepted, as a crash leaves one, unless `require_complete` is set.
pub fn read_audio(path: &Path, key: &[u8; 32], require_complete: bool) -> Result<Vec<f32>> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let data = fs::read(path)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !data.starts_with(AUDIO_MAGIC) || data.len() < AUDIO_MAGIC.len() + 8 {
        return Err(AudioCorrupted(format!("{name} ist keine Audiodatei von Lokalschrift")).into());
    }
    let cipher = cipher(key);
    let track = track_id(path);
    let file_id = &data[AUDIO_MAGIC.len()..AUDIO_MAGIC.len() + 8];
    let mut position = AUDIO_MAGIC.len() + 8;
    let mut samples = Vec::new();
    let (mut index, mut complete) = (0u32, false);
    while position + 4 <= data.len() {
        if complete {
            return Err(AudioCorrupted(format!("{name} enthält Daten nach dem Ende")).into());
        }
        let size =
            u32::from_le_bytes(data[position..position + 4].try_into().expect("4 bytes")) as usize;
        let start = position + 4;
        if start.checked_add(size).is_none_or(|end| end > data.len()) {
            break; // cut off mid-block by a crash
        }
        let mut nonce = [0u8; 12];
        nonce[..8].copy_from_slice(file_id);
        nonce[8..].copy_from_slice(&index.to_le_bytes());
        let sealed = &data[start..start + size];
        let aad = associated(&track, &nonce, false);
        match cipher.decrypt(
            &Nonce::from(nonce),
            Payload {
                msg: sealed,
                aad: &aad,
            },
        ) {
            Ok(block) => {
                for pair in block.as_chunks::<2>().0 {
                    samples.push(f32::from(i16::from_le_bytes([pair[0], pair[1]])) / 32768.0);
                }
            }
            Err(_) => {
                let aad = associated(&track, &nonce, true);
                cipher
                    .decrypt(
                        &Nonce::from(nonce),
                        Payload {
                            msg: sealed,
                            aad: &aad,
                        },
                    )
                    .map_err(|_| {
                        AudioCorrupted(format!(
                            "{name} hat die Echtheitsprüfung bei Block {index} nicht bestanden"
                        ))
                    })?;
                complete = true;
            }
        }
        position = start + size;
        index += 1;
    }
    if require_complete && !complete {
        return Err(AudioCorrupted(format!("{name} wurde abgeschnitten")).into());
    }
    Ok(samples)
}

/// The PCM data of a 16-bit WAV file, tolerating a header that was never finished.
fn wav_pcm(data: &[u8]) -> Option<&[u8]> {
    if data.len() < 12 || &data[..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return None;
    }
    let mut position = 12;
    while position + 8 <= data.len() {
        let size = u32::from_le_bytes(data[position + 4..position + 8].try_into().ok()?) as usize;
        let start = position + 8;
        if &data[position..position + 4] == b"data" {
            let end = start.saturating_add(size).min(data.len());
            return Some(&data[start..end]);
        }
        position = start.checked_add(size)?.checked_add(size % 2)?;
    }
    None
}

/// Convert plaintext WAVs kept by earlier versions, removing each once its copy checks out.
pub fn encrypt_existing_audio(meetings_dir: &Path, key: &[u8; 32]) -> Result<usize> {
    let mut converted = 0;
    for source in tracks(meetings_dir, "wav") {
        let target = source.with_extension("enc");
        if target.exists() {
            // Only a verified copy ever gets this name, so a crash stopped us just before cleaning up.
            remove_plaintext(&source);
            continue;
        }
        let bytes = fs::read(&source)?;
        let pcm: &[u8] = if bytes.len() > 44 {
            match wav_pcm(&bytes) {
                Some(pcm) => pcm,
                None => {
                    crate::log::warn("skipped an unreadable audio file in a meeting");
                    continue;
                }
            }
        } else {
            &[]
        };
        let partial = source.with_extension("encrypting");
        let mut writer = AudioWriter::create(&partial, key)?;
        writer.write_pcm(pcm)?;
        writer.close()?;
        anyhow::ensure!(
            read_audio(&partial, key, true)?.len() == pcm.len() / 2,
            "beim Verschlüsseln des Audios gingen Daten verloren"
        );
        fs::rename(&partial, &target)?;
        remove_plaintext(&source);
        converted += 1;
    }
    if converted > 0 {
        crate::log::info(&format!("encrypted {converted} existing audio files"));
    }
    Ok(converted)
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u8; 32] = [7; 32];
    const OTHER: [u8; 32] = [8; 32];

    use crate::test_support::temp_dir;

    fn pcm(samples: usize) -> Vec<u8> {
        (0..samples)
            .flat_map(|i| ((i % 2000) as i16).to_le_bytes())
            .collect()
    }

    fn write(path: &Path, data: &[u8]) {
        let mut writer = AudioWriter::create(path, &KEY).unwrap();
        writer.write_pcm(data).unwrap();
        writer.close().unwrap();
    }

    #[test]
    fn dpapi_round_trip_hides_the_data() {
        let wrapped = protect(b"geheimer schluessel").unwrap();
        assert!(!wrapped.windows(7).any(|w| w == b"geheime"));
        assert_eq!(unprotect(&wrapped).unwrap(), b"geheimer schluessel");
    }

    #[test]
    fn key_is_generated_once_and_not_stored_in_the_clear() {
        let dir = temp_dir();
        let keys = load_keys(&dir).unwrap();
        assert!(keys.database != keys.audio);
        assert!(load_keys(&dir).unwrap() == keys);
        let stored = fs::read(dir.join(KEY_FILE)).unwrap();
        assert!(
            !stored
                .windows(32)
                .any(|w| w == keys.database || w == keys.audio)
        );
    }

    #[test]
    fn each_install_gets_its_own_key() {
        assert!(load_keys(&temp_dir()).unwrap() != load_keys(&temp_dir()).unwrap());
    }

    #[test]
    fn a_damaged_key_is_reported_not_replaced() {
        let dir = temp_dir();
        load_keys(&dir).unwrap();
        fs::write(dir.join(KEY_FILE), b"not a dpapi blob").unwrap();
        assert!(
            load_keys(&dir)
                .err()
                .unwrap()
                .downcast_ref::<KeyUnavailable>()
                .is_some()
        );
        assert_eq!(fs::read(dir.join(KEY_FILE)).unwrap(), b"not a dpapi blob");
    }

    #[test]
    fn a_missing_key_with_encrypted_data_is_reported_not_regenerated() {
        let dir = temp_dir();
        fs::create_dir_all(dir.join("meetings/1")).unwrap();
        write(&dir.join("meetings/1/mic.enc"), &pcm(10));
        assert!(load_keys(&dir).is_err());
        assert!(!dir.join(KEY_FILE).exists());
    }

    #[test]
    fn audio_is_encrypted_and_reads_back() {
        let path = temp_dir().join("a.enc");
        let data = pcm(40_000);
        write(&path, &data);
        let raw = fs::read(&path).unwrap();
        assert!(!raw.windows(2000).any(|w| w == &data[..2000]));
        let samples = read_audio(&path, &KEY, true).unwrap();
        assert_eq!(samples.len(), 40_000);
        assert_eq!(samples[1], 1.0 / 32768.0);
    }

    #[test]
    fn same_audio_encrypts_differently() {
        let dir = temp_dir();
        write(&dir.join("a.enc"), &pcm(1000));
        write(&dir.join("b.enc"), &pcm(1000));
        assert_ne!(
            fs::read(dir.join("a.enc")).unwrap()[16..],
            fs::read(dir.join("b.enc")).unwrap()[16..]
        );
    }

    #[test]
    fn wrong_key_is_rejected() {
        let path = temp_dir().join("a.enc");
        write(&path, &pcm(1000));
        assert!(read_audio(&path, &OTHER, false).is_err());
    }

    #[test]
    fn a_crash_only_loses_the_block_being_written() {
        let path = temp_dir().join("a.enc");
        write(&path, &pcm(40_000));
        let data = fs::read(&path).unwrap();
        fs::write(&path, &data[..data.len() - 5]).unwrap();
        assert_eq!(read_audio(&path, &KEY, false).unwrap().len(), 40_000);
        assert!(read_audio(&path, &KEY, true).is_err());
        fs::write(&path, &data[..data.len() - 5 - 20 - 5]).unwrap();
        assert_eq!(
            read_audio(&path, &KEY, false).unwrap().len(),
            AUDIO_BLOCK_BYTES
        );
    }

    #[test]
    fn a_recording_is_readable_before_it_is_closed() {
        let path = temp_dir().join("a.enc");
        let mut writer = AudioWriter::create(&path, &KEY).unwrap();
        writer.write_pcm(&pcm(AUDIO_BLOCK_BYTES)).unwrap();
        assert_eq!(
            read_audio(&path, &KEY, false).unwrap().len(),
            AUDIO_BLOCK_BYTES
        );
        writer.close().unwrap();
    }

    #[test]
    fn audio_cut_to_nothing_is_caught_when_required() {
        let path = temp_dir().join("a.enc");
        write(&path, &pcm(40_000));
        let head = fs::read(&path).unwrap()[..16].to_vec();
        fs::write(&path, head).unwrap();
        assert!(read_audio(&path, &KEY, false).unwrap().is_empty());
        assert!(read_audio(&path, &KEY, true).is_err());
    }

    #[test]
    fn data_after_the_end_is_rejected() {
        let path = temp_dir().join("a.enc");
        write(&path, &pcm(1000));
        let data = fs::read(&path).unwrap();
        fs::write(&path, [&data[..], &data[16..]].concat()).unwrap();
        assert!(read_audio(&path, &KEY, false).is_err());
    }

    #[test]
    fn swapping_tracks_or_meetings_is_detected() {
        let dir = temp_dir();
        fs::create_dir_all(dir.join("1")).unwrap();
        fs::create_dir_all(dir.join("2")).unwrap();
        write(&dir.join("1/mic.enc"), &pcm(1000));
        fs::copy(dir.join("1/mic.enc"), dir.join("1/system.enc")).unwrap();
        fs::copy(dir.join("1/mic.enc"), dir.join("2/mic.enc")).unwrap();
        assert!(read_audio(&dir.join("1/system.enc"), &KEY, false).is_err());
        assert!(read_audio(&dir.join("2/mic.enc"), &KEY, false).is_err());
        assert_eq!(
            read_audio(&dir.join("1/mic.enc"), &KEY, false)
                .unwrap()
                .len(),
            1000
        );
    }

    #[test]
    fn tampering_and_reordering_are_detected() {
        let path = temp_dir().join("a.enc");
        write(&path, &pcm(AUDIO_BLOCK_BYTES));
        let original = fs::read(&path).unwrap();
        let mut flipped = original.clone();
        flipped[40] ^= 1;
        fs::write(&path, flipped).unwrap();
        assert!(read_audio(&path, &KEY, false).is_err());
        let block = 4 + AUDIO_BLOCK_BYTES + 16;
        let swapped = [
            &original[..16],
            &original[16 + block..16 + 2 * block],
            &original[16..16 + block],
            &original[16 + 2 * block..],
        ]
        .concat();
        fs::write(&path, swapped).unwrap();
        assert!(read_audio(&path, &KEY, false).is_err());
    }

    fn wav(data: &[u8]) -> Vec<u8> {
        let mut out = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&[1, 0, 1, 0]);
        out.extend_from_slice(&16_000u32.to_le_bytes());
        out.extend_from_slice(&32_000u32.to_le_bytes());
        out.extend_from_slice(&[2, 0, 16, 0]);
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
        out
    }

    #[test]
    fn kept_wavs_are_converted_and_removed() {
        let dir = temp_dir();
        let folder = dir.join("2");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("system.wav"), wav(&pcm(20_000))).unwrap();
        fs::write(folder.join("mic.wav"), wav(&[])).unwrap();
        assert_eq!(encrypt_existing_audio(&dir, &KEY).unwrap(), 2);
        assert!(!folder.join("system.wav").exists() && !folder.join("mic.wav").exists());
        assert_eq!(
            read_audio(&folder.join("system.enc"), &KEY, true)
                .unwrap()
                .len(),
            20_000
        );
        assert!(
            read_audio(&folder.join("mic.enc"), &KEY, true)
                .unwrap()
                .is_empty()
        );
        assert_eq!(encrypt_existing_audio(&dir, &KEY).unwrap(), 0);
    }

    #[test]
    fn a_half_wiped_wav_cant_stop_startup() {
        let dir = temp_dir();
        let folder = dir.join("2");
        fs::create_dir_all(&folder).unwrap();
        write(&folder.join("system.enc"), &pcm(1000));
        fs::write(folder.join("system.wav"), vec![0u8; 1000]).unwrap();
        fs::write(folder.join("mic.wav"), vec![0u8; 1000]).unwrap();
        assert_eq!(encrypt_existing_audio(&dir, &KEY).unwrap(), 0);
        assert!(!folder.join("system.wav").exists());
        assert_eq!(
            read_audio(&folder.join("system.enc"), &KEY, false)
                .unwrap()
                .len(),
            1000
        );
        assert!(folder.join("mic.wav").exists());
    }
}
