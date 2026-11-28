//! Encrypted backups: everything needed to get your data back on another computer or Windows account,
//! protected by a passphrase you choose instead of by Windows.
//!
//! A backup holds the master key, a copy of the database and the meeting audio that's kept, which are
//! all encrypted with that key already. The file as a whole is encrypted once more with a key derived
//! from the passphrase by Argon2id, in sealed chunks like the audio: each chunk's seal covers its
//! number and the file's header, and the last one is marked, so a reordered, swapped or cut-off file
//! doesn't read back. Models aren't included, as they can be downloaded again.
//!
//! Restoring never touches the data in use. It unpacks into a folder of its own and checks that the
//! database opens, and the next start moves the data that was here into a folder of its own, kept,
//! and the backup into its place. Every step of that can be interrupted and picked up again.

use crate::secure::{self, DATABASE_FILE, KEY_FILE};
use crate::store;
#[cfg(test)]
use crate::store::Store;
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use anyhow::{Context, Result, anyhow, bail, ensure};
use argon2::{Algorithm, Argon2, Params, Version};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

/// The file extension backups get.
pub const EXTENSION: &str = "lokalschrift";
/// The shortest passphrase accepted.
pub const MIN_PASSPHRASE_CHARS: usize = 10;

const MAGIC: &[u8; 8] = b"LSBACKUP";
const FORMAT: u8 = 1;
const HEADER_BYTES: usize = MAGIC.len() + 1 + 3 * 4 + 16;
/// How much plaintext each sealed chunk holds.
const CHUNK_BYTES: usize = 1 << 20;
const TAG_BYTES: usize = 16;
const FINAL: &[u8] = b"final";
/// Where a restore is unpacked, inside the data folder, so it can be moved into place.
const STAGING: &str = "wiederherstellung";
/// Written last into the unpacked restore, naming the folder the data in use moves to.
const READY: &str = "bereit";
const ASIDE_PREFIX: &str = "vor-wiederherstellung-";
const MEETINGS: &str = "meetings";
/// Names of entries in the backup that aren't files of the data folder.
const MASTER_ENTRY: &str = "master-key";
const INFO_ENTRY: &str = "info.json";
const MAX_INFO_BYTES: u64 = 64 * 1024;

/// How hard the passphrase is to guess at: Argon2id with this much memory, in KiB, passes and lanes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cost {
    memory_kib: u32,
    passes: u32,
    lanes: u32,
}

/// About half a second on a current laptop, and 64 MiB of memory per guess.
const COST: Cost = Cost {
    memory_kib: 64 * 1024,
    passes: 3,
    lanes: 1,
};

/// What a backup says about itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupInfo {
    /// When it was made, as local time.
    pub created: String,
    /// The version of Lokalschrift that made it.
    pub version: String,
    /// How many meetings kept audio in it.
    pub meetings_with_audio: usize,
}

struct Header {
    cost: Cost,
    salt: [u8; 16],
}

impl Header {
    fn bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(HEADER_BYTES);
        bytes.extend_from_slice(MAGIC);
        bytes.push(FORMAT);
        for value in [self.cost.memory_kib, self.cost.passes, self.cost.lanes] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(&self.salt);
        bytes
    }

    fn parse(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < HEADER_BYTES || &bytes[..MAGIC.len()] != MAGIC {
            bail!("Das ist keine Sicherung von Lokalschrift.");
        }
        let format = bytes[MAGIC.len()];
        if format != FORMAT {
            bail!(
                "Diese Sicherung stammt aus einer neueren Version von Lokalschrift. Aktualisiere Lokalschrift, um sie zu öffnen."
            );
        }
        let number = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().expect("4 bytes"));
        let at = MAGIC.len() + 1;
        let cost = Cost {
            memory_kib: number(at),
            passes: number(at + 4),
            lanes: number(at + 8),
        };
        // A made-up file mustn't make opening it take all memory or forever.
        ensure!(
            cost.memory_kib <= 1024 * 1024
                && (1..=16).contains(&cost.passes)
                && (1..=16).contains(&cost.lanes),
            "Die Sicherung ist beschädigt."
        );
        let mut salt = [0u8; 16];
        salt.copy_from_slice(&bytes[at + 12..HEADER_BYTES]);
        Ok(Header { cost, salt })
    }

    fn cipher(&self, passphrase: &str) -> Result<Aes256Gcm> {
        let params = Params::new(
            self.cost.memory_kib,
            self.cost.passes,
            self.cost.lanes,
            Some(32),
        )
        .map_err(|e| anyhow!("Die Sicherung ist beschädigt: {e}"))?;
        let mut key = [0u8; 32];
        Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
            .hash_password_into(passphrase.as_bytes(), &self.salt, &mut key)
            .map_err(|e| anyhow!("Der Schlüssel konnte nicht abgeleitet werden: {e}"))?;
        Ok(Aes256Gcm::new(&Key::<Aes256Gcm>::from(key)))
    }
}

fn nonce(index: u64) -> [u8; 12] {
    let mut nonce = [0u8; 12];
    nonce[4..].copy_from_slice(&index.to_le_bytes());
    nonce
}

fn associated(header: &[u8], index: u64, last: bool) -> Vec<u8> {
    let mut data = header.to_vec();
    data.extend_from_slice(&index.to_le_bytes());
    if last {
        data.extend_from_slice(FINAL);
    }
    data
}

/// Encrypts what's written to it in sealed chunks. `finish` seals the last one.
struct Sealing<W: Write> {
    output: W,
    cipher: Aes256Gcm,
    header: Vec<u8>,
    index: u64,
    buffer: Vec<u8>,
}

impl<W: Write> Sealing<W> {
    fn seal(&mut self, chunk: &[u8], last: bool) -> io::Result<()> {
        let aad = associated(&self.header, self.index, last);
        let sealed = self
            .cipher
            .encrypt(
                &Nonce::from(nonce(self.index)),
                Payload {
                    msg: chunk,
                    aad: &aad,
                },
            )
            .map_err(|_| io::Error::other("die Sicherung konnte nicht verschlüsselt werden"))?;
        self.output
            .write_all(&(sealed.len() as u32).to_le_bytes())?;
        self.output.write_all(&sealed)?;
        self.index += 1;
        Ok(())
    }

    fn finish(mut self) -> io::Result<W> {
        let rest = std::mem::take(&mut self.buffer);
        self.seal(&rest, true)?;
        self.output.flush()?;
        Ok(self.output)
    }
}

impl<W: Write> Write for Sealing<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buffer.extend_from_slice(data);
        // More than a chunk, so the last chunk is never empty unless the whole stream is.
        while self.buffer.len() > CHUNK_BYTES {
            let rest = self.buffer.split_off(CHUNK_BYTES);
            let chunk = std::mem::replace(&mut self.buffer, rest);
            self.seal(&chunk, false)?;
        }
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Decrypts and checks a backup's chunks as they're read. Reading past the end fails unless the
/// last chunk was marked as the last.
struct Opening<R: Read> {
    input: R,
    cipher: Aes256Gcm,
    header: Vec<u8>,
    index: u64,
    plain: Vec<u8>,
    position: usize,
    finished: bool,
}

fn broken(text: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, text.to_string())
}

impl<R: Read> Opening<R> {
    fn next_chunk(&mut self) -> io::Result<()> {
        let mut size = [0u8; 4];
        match self.input.read_exact(&mut size) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
                return Err(broken(
                    "Die Sicherung ist unvollständig, die Datei wurde abgeschnitten.",
                ));
            }
            Err(error) => return Err(error),
        }
        let size = u32::from_le_bytes(size) as usize;
        if size > CHUNK_BYTES + TAG_BYTES {
            return Err(broken("Die Sicherung ist beschädigt."));
        }
        let mut sealed = vec![0u8; size];
        self.input.read_exact(&mut sealed).map_err(|error| {
            if error.kind() == io::ErrorKind::UnexpectedEof {
                broken("Die Sicherung ist unvollständig, die Datei wurde abgeschnitten.")
            } else {
                error
            }
        })?;
        let open = |last: bool| {
            let aad = associated(&self.header, self.index, last);
            self.cipher
                .decrypt(
                    &Nonce::from(nonce(self.index)),
                    Payload {
                        msg: &sealed,
                        aad: &aad,
                    },
                )
                .ok()
        };
        let (plain, last) = match open(false) {
            Some(plain) => (plain, false),
            None => match open(true) {
                Some(plain) => (plain, true),
                None if self.index == 0 => {
                    return Err(broken(
                        "Die Passphrase stimmt nicht, oder die Sicherung ist beschädigt.",
                    ));
                }
                None => return Err(broken("Die Sicherung ist beschädigt.")),
            },
        };
        if last {
            let mut more = [0u8; 1];
            if self.input.read(&mut more)? != 0 {
                return Err(broken("Die Sicherung enthält Daten nach ihrem Ende."));
            }
            self.finished = true;
        }
        self.plain = plain;
        self.position = 0;
        self.index += 1;
        Ok(())
    }
}

impl<R: Read> Read for Opening<R> {
    fn read(&mut self, target: &mut [u8]) -> io::Result<usize> {
        while self.position == self.plain.len() {
            if self.finished {
                return Ok(0);
            }
            self.next_chunk()?;
        }
        let count = target.len().min(self.plain.len() - self.position);
        target[..count].copy_from_slice(&self.plain[self.position..self.position + count]);
        self.position += count;
        Ok(count)
    }
}

const ENTRY: u8 = 1;
const END: u8 = 0;

fn write_entry(output: &mut impl Write, name: &str, size: u64, data: &mut impl Read) -> Result<()> {
    output.write_all(&[ENTRY])?;
    output.write_all(&(name.len() as u16).to_le_bytes())?;
    output.write_all(name.as_bytes())?;
    output.write_all(&size.to_le_bytes())?;
    let copied = io::copy(&mut data.take(size), output)?;
    ensure!(
        copied == size,
        "{name} wurde kürzer, während es gesichert wurde"
    );
    Ok(())
}

fn write_file(output: &mut impl Write, name: &str, file: &mut File) -> Result<()> {
    let size = file.metadata()?.len();
    write_entry(output, name, size, file)
}

/// The meeting audio to back up, as entry names and where each is.
fn meeting_tracks(data_dir: &Path) -> Vec<(String, PathBuf)> {
    secure::tracks(&data_dir.join(MEETINGS), "enc")
        .into_iter()
        .filter_map(|path| {
            let meeting = path.parent()?.file_name()?.to_str()?.to_string();
            let file = path.file_name()?.to_str()?.to_string();
            let name = format!("{MEETINGS}/{meeting}/{file}");
            valid_track(&name).then_some((name, path))
        })
        .collect()
}

/// Whether an entry name is a meeting's audio, `meetings/<number>/<name>.enc`, and nothing that could
/// reach outside the folder it's unpacked into.
fn valid_track(name: &str) -> bool {
    let parts: Vec<&str> = name.split('/').collect();
    let [MEETINGS, meeting, file] = parts.as_slice() else {
        return false;
    };
    let Some(stem) = file.strip_suffix(".enc") else {
        return false;
    };
    (1..=19).contains(&meeting.len())
        && meeting.bytes().all(|b| b.is_ascii_digit())
        && (1..=64).contains(&stem.len())
        && stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn info_json(info: &BackupInfo) -> String {
    serde_json::json!({
        "created": info.created,
        "version": info.version,
        "meetings_with_audio": info.meetings_with_audio,
    })
    .to_string()
}

fn parse_info(text: &[u8]) -> Result<BackupInfo> {
    let value: serde_json::Value =
        serde_json::from_slice(text).context("Die Sicherung ist beschädigt.")?;
    let field = |name: &str| value[name].as_str().unwrap_or_default().to_string();
    Ok(BackupInfo {
        created: field("created"),
        version: field("version"),
        meetings_with_audio: value["meetings_with_audio"].as_u64().unwrap_or(0) as usize,
    })
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name: OsString = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// Back up everything in `data_dir` to `target`, protected by `passphrase`, then read it back to make
/// sure it opens.
pub fn create(
    target: &Path,
    passphrase: &str,
    data_dir: &Path,
    export: ExportDatabase<'_>,
) -> Result<BackupInfo> {
    create_with(target, passphrase, data_dir, export, COST)
}

/// How the database gets copied: to a path, encrypted with a key. Only this needs the store, so the
/// store is held just while it runs, not while the audio is written and the backup checked.
pub type ExportDatabase<'a> = &'a dyn Fn(&Path, &[u8; 32]) -> Result<()>;

fn create_with(
    target: &Path,
    passphrase: &str,
    data_dir: &Path,
    export: ExportDatabase<'_>,
    cost: Cost,
) -> Result<BackupInfo> {
    ensure!(
        passphrase.chars().count() >= MIN_PASSPHRASE_CHARS,
        "Die Passphrase braucht mindestens {MIN_PASSPHRASE_CHARS} Zeichen."
    );
    let master = secure::read_master(data_dir)?;
    let keys = secure::keys_from_master(&master);
    let copy = data_dir.join("sicherung.db");
    let partial = with_suffix(target, ".teil");
    let result = (|| -> Result<BackupInfo> {
        export(&copy, &keys.database).context("Die Datenbank konnte nicht kopiert werden")?;
        let mut salt = [0u8; 16];
        getrandom::fill(&mut salt).map_err(|e| anyhow!("keine sicheren Zufallszahlen: {e}"))?;
        let header = Header { cost, salt };
        let header_bytes = header.bytes();
        let mut file = File::create(&partial)
            .with_context(|| format!("{} konnte nicht angelegt werden", target.display()))?;
        file.write_all(&header_bytes)?;
        let mut output = Sealing {
            output: BufWriter::new(file),
            cipher: header.cipher(passphrase)?,
            header: header_bytes,
            index: 0,
            buffer: Vec::with_capacity(CHUNK_BYTES * 2),
        };
        write_entry(
            &mut output,
            MASTER_ENTRY,
            master.len() as u64,
            &mut master.as_slice(),
        )?;
        let mut database = File::open(&copy)?;
        write_file(&mut output, DATABASE_FILE, &mut database)?;
        drop(database);
        let mut meetings: Vec<String> = Vec::new();
        for (name, path) in meeting_tracks(data_dir) {
            // A meeting that finished transcribing meanwhile has its audio removed, and that's fine.
            let mut file = match File::open(&path) {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => {
                    return Err(error)
                        .with_context(|| format!("{name} konnte nicht gelesen werden"));
                }
            };
            write_file(&mut output, &name, &mut file)?;
            let meeting = name.split('/').nth(1).unwrap_or_default().to_string();
            if meetings.last() != Some(&meeting) {
                meetings.push(meeting);
            }
        }
        let info = BackupInfo {
            created: chrono::Local::now().format("%d.%m.%Y %H:%M").to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            meetings_with_audio: meetings.len(),
        };
        let text = info_json(&info);
        write_entry(
            &mut output,
            INFO_ENTRY,
            text.len() as u64,
            &mut text.as_bytes(),
        )?;
        output.write_all(&[END])?;
        let file = output
            .finish()?
            .into_inner()
            .map_err(|e| anyhow!("Die Sicherung konnte nicht geschrieben werden: {e}"))?;
        file.sync_all()?;
        drop(file);
        // A backup that doesn't open is worse than none, as it would be trusted. Checked before it
        // takes the place of whatever had that name, which may be an older backup that works.
        read_entries(&partial, passphrase, |_, _, data| {
            io::copy(data, &mut io::sink())?;
            Ok(())
        })
        .context("Die Sicherung ließ sich zur Probe nicht öffnen")?;
        fs::rename(&partial, target)
            .with_context(|| format!("{} konnte nicht angelegt werden", target.display()))?;
        Ok(info)
    })();
    let _ = fs::remove_file(&copy);
    let _ = fs::remove_file(&partial);
    let info = result?;
    crate::log::info("made a backup");
    Ok(info)
}

/// Read every entry of a backup in order, handing each to `entry` with its name and size. Fails on the
/// first one that doesn't check out.
fn read_entries(
    source: &Path,
    passphrase: &str,
    mut entry: impl FnMut(&str, u64, &mut dyn Read) -> Result<()>,
) -> Result<()> {
    let mut file = BufReader::new(
        File::open(source)
            .with_context(|| format!("{} konnte nicht geöffnet werden", source.display()))?,
    );
    let mut header_bytes = vec![0u8; HEADER_BYTES];
    file.read_exact(&mut header_bytes)
        .map_err(|_| anyhow!("Das ist keine Sicherung von Lokalschrift."))?;
    let header = Header::parse(&header_bytes)?;
    let mut input = Opening {
        input: file,
        cipher: header.cipher(passphrase)?,
        header: header_bytes,
        index: 0,
        plain: Vec::new(),
        position: 0,
        finished: false,
    };
    loop {
        let mut kind = [0u8; 1];
        input.read_exact(&mut kind)?;
        match kind[0] {
            END => break,
            ENTRY => {}
            _ => bail!("Die Sicherung ist beschädigt."),
        }
        let mut length = [0u8; 2];
        input.read_exact(&mut length)?;
        let mut name = vec![0u8; u16::from_le_bytes(length) as usize];
        input.read_exact(&mut name)?;
        let name = String::from_utf8(name).map_err(|_| anyhow!("Die Sicherung ist beschädigt."))?;
        let mut size = [0u8; 8];
        input.read_exact(&mut size)?;
        let size = u64::from_le_bytes(size);
        let mut data = (&mut input).take(size);
        entry(&name, size, &mut data)?;
        ensure!(data.limit() == 0, "Die Sicherung ist beschädigt.");
    }
    let mut rest = [0u8; 1];
    ensure!(input.read(&mut rest)? == 0, "Die Sicherung ist beschädigt.");
    Ok(())
}

/// Unpack a backup for the next start to put in place, and check it on the way. Nothing in use
/// changes. Returns what the backup says about itself.
pub fn prepare_restore(source: &Path, passphrase: &str, data_dir: &Path) -> Result<BackupInfo> {
    let staging = data_dir.join(STAGING);
    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }
    fs::create_dir_all(staging.join(MEETINGS))?;
    let result = unpack(source, passphrase, &staging);
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result
}

fn unpack(source: &Path, passphrase: &str, staging: &Path) -> Result<BackupInfo> {
    let mut master: Option<Vec<u8>> = None;
    let mut info: Option<BackupInfo> = None;
    let mut database = false;
    read_entries(source, passphrase, |name, size, data| {
        match name {
            MASTER_ENTRY => {
                ensure!(size == 32, "Die Sicherung ist beschädigt.");
                let mut key = Vec::with_capacity(32);
                data.read_to_end(&mut key)?;
                master = Some(key);
            }
            INFO_ENTRY => {
                ensure!(size <= MAX_INFO_BYTES, "Die Sicherung ist beschädigt.");
                let mut text = Vec::new();
                data.read_to_end(&mut text)?;
                info = Some(parse_info(&text)?);
            }
            DATABASE_FILE => {
                let mut file = File::create(staging.join(DATABASE_FILE))?;
                io::copy(data, &mut file)?;
                file.sync_all()?;
                database = true;
            }
            track if valid_track(track) => {
                let path = staging.join(track);
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent)?;
                }
                let mut file = File::create(&path)?;
                io::copy(data, &mut file)?;
                file.sync_all()?;
            }
            _ => bail!("Die Sicherung enthält etwas Unbekanntes und wird deshalb nicht verwendet."),
        }
        Ok(())
    })?;
    let master = master.context("Der Sicherung fehlt ihr Schlüssel.")?;
    ensure!(database, "Der Sicherung fehlt die Datenbank.");
    let keys = secure::keys_from_master(&master);
    store::check_encrypted(&staging.join(DATABASE_FILE), &keys.database)
        .context("Die Datenbank der Sicherung lässt sich nicht öffnen")?;
    // From here on the key belongs to this Windows account, like one made here.
    fs::write(staging.join(KEY_FILE), secure::protect(&master)?)?;
    let aside = format!(
        "{ASIDE_PREFIX}{}",
        chrono::Local::now().format("%Y-%m-%d-%H%M%S")
    );
    fs::write(staging.join(READY), aside)?;
    crate::log::info("unpacked a backup to restore at the next start");
    Ok(info.unwrap_or(BackupInfo {
        created: String::new(),
        version: String::new(),
        meetings_with_audio: 0,
    }))
}

/// What a restart to put a backup in place passes, so the new start waits for this one to end.
pub const RESTARTED: &str = "--restored";

/// Start Lokalschrift again, to put an unpacked backup in place. The caller ends itself after this.
pub fn restart() -> Result<()> {
    let program = std::env::current_exe()?;
    std::process::Command::new(program)
        .arg(RESTARTED)
        .spawn()
        .context("Lokalschrift konnte nicht gestartet werden")?;
    Ok(())
}

/// Whether a restore is unpacked and waits for the next start.
pub fn restore_waiting(data_dir: &Path) -> bool {
    staging_dir(data_dir).join(READY).is_file()
}

/// Where a restore is unpacked until the next start puts it in place.
pub fn staging_dir(data_dir: &Path) -> PathBuf {
    data_dir.join(STAGING)
}

/// Call off an unpacked restore, so the next start leaves the data as it is.
pub fn cancel_restore(data_dir: &Path) -> Result<()> {
    let staging = staging_dir(data_dir);
    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }
    crate::log::info("called off a restore");
    Ok(())
}

/// Put an unpacked backup in place, before anything opens the data. The data that was here moves to
/// a folder of its own, which this returns. An unpack that didn't finish is removed instead.
pub fn apply_restore(data_dir: &Path) -> Result<Option<PathBuf>> {
    let staging = data_dir.join(STAGING);
    if !staging.exists() {
        return Ok(None);
    }
    let ready = staging.join(READY);
    if !ready.is_file() {
        fs::remove_dir_all(&staging)?;
        return Ok(None);
    }
    let aside_name = fs::read_to_string(&ready)?.trim().to_string();
    ensure!(
        aside_name.starts_with(ASIDE_PREFIX)
            && aside_name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-'),
        "Die vorbereitete Wiederherstellung ist beschädigt. Lösche den Ordner {} und stelle die Sicherung erneut wieder her.",
        staging.display()
    );
    let aside = data_dir.join(&aside_name);
    fs::create_dir_all(&aside)?;
    // A journal left by the old database would be applied to the new one, so it goes first.
    for suffix in ["-journal", "-wal", "-shm"] {
        let name = format!("{DATABASE_FILE}{suffix}");
        let leftover = data_dir.join(&name);
        if leftover.exists() {
            fs::rename(&leftover, aside.join(&name))?;
        }
    }
    // Each in two steps that a later start can finish: what's here moves aside only while its
    // replacement still waits, so nothing restored ever moves aside.
    for name in [KEY_FILE, DATABASE_FILE, MEETINGS] {
        let staged = staging.join(name);
        if !staged.exists() {
            continue;
        }
        let current = data_dir.join(name);
        if current.exists() {
            fs::rename(&current, aside.join(name)).with_context(|| {
                format!("{} konnte nicht beiseitegelegt werden", current.display())
            })?;
        }
        fs::rename(&staged, &current)
            .with_context(|| format!("{} konnte nicht eingesetzt werden", current.display()))?;
    }
    fs::remove_dir_all(&staging)?;
    crate::log::info("restored a backup");
    let kept_anything = fs::read_dir(&aside)?.next().is_some();
    if kept_anything {
        Ok(Some(aside))
    } else {
        fs::remove_dir(&aside)?;
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Cheap enough for tests. A real backup uses `COST`.
    const TEST_COST: Cost = Cost {
        memory_kib: 64,
        passes: 1,
        lanes: 1,
    };
    const PASSPHRASE: &str = "lange genug, wirklich";

    /// A data folder as Lokalschrift leaves it, with a master key, a store and one meeting's audio.
    fn data_folder() -> (PathBuf, Store) {
        let dir = crate::test_support::temp_dir();
        let keys = secure::load_keys(&dir).unwrap();
        let store = Store::open(&dir.join(DATABASE_FILE), &keys.database).unwrap();
        store.set_word("lokal schrift", "Lokalschrift").unwrap();
        let track = dir.join(MEETINGS).join("7").join("mic.enc");
        fs::create_dir_all(track.parent().unwrap()).unwrap();
        let mut writer = secure::AudioWriter::create(&track, &keys.audio).unwrap();
        writer.write_samples(&[0.25; 48_000]).unwrap();
        writer.close().unwrap();
        (dir, store)
    }

    fn backup_of(dir: &Path, store: &Store) -> PathBuf {
        let target = dir.join("sicherung.lokalschrift");
        create_with(
            &target,
            PASSPHRASE,
            dir,
            &|path, key| store.export_encrypted(path, key),
            TEST_COST,
        )
        .unwrap();
        target
    }

    #[test]
    fn a_backup_restores_into_another_folder_and_opens_there() {
        let (from, store) = data_folder();
        let backup = backup_of(&from, &store);
        let to = crate::test_support::temp_dir();
        let info = prepare_restore(&backup, PASSPHRASE, &to).unwrap();
        assert_eq!(info.meetings_with_audio, 1);
        assert_eq!(info.version, env!("CARGO_PKG_VERSION"));
        assert!(restore_waiting(&to));
        assert_eq!(apply_restore(&to).unwrap(), None);
        assert!(!to.join(STAGING).exists());
        let keys = secure::load_keys(&to).unwrap();
        let restored = Store::open(&to.join(DATABASE_FILE), &keys.database).unwrap();
        assert_eq!(restored.dictionary().unwrap().len(), 1);
        let samples = secure::read_audio(
            &to.join(MEETINGS).join("7").join("mic.enc"),
            &keys.audio,
            true,
        )
        .unwrap();
        assert_eq!(samples.len(), 48_000);
    }

    #[test]
    fn the_data_that_was_there_is_kept_aside() {
        let (from, store) = data_folder();
        let backup = backup_of(&from, &store);
        let (to, other) = data_folder();
        drop(other);
        fs::write(to.join("fova.db-journal"), b"old").unwrap();
        prepare_restore(&backup, PASSPHRASE, &to).unwrap();
        let aside = apply_restore(&to).unwrap().expect("the old data is kept");
        assert!(aside.join(KEY_FILE).is_file());
        assert!(aside.join(DATABASE_FILE).is_file());
        assert!(aside.join(MEETINGS).join("7").join("mic.enc").is_file());
        assert!(aside.join("fova.db-journal").is_file());
        assert!(!to.join("fova.db-journal").exists());
        assert!(secure::load_keys(&to).is_ok());
    }

    #[test]
    fn an_interrupted_restore_is_finished_by_the_next_start() {
        let (from, store) = data_folder();
        let backup = backup_of(&from, &store);
        let (to, other) = data_folder();
        drop(other);
        prepare_restore(&backup, PASSPHRASE, &to).unwrap();
        // As if the first start stopped right after moving the key aside.
        let aside_name = fs::read_to_string(to.join(STAGING).join(READY)).unwrap();
        let aside = to.join(aside_name.trim());
        fs::create_dir_all(&aside).unwrap();
        fs::rename(to.join(KEY_FILE), aside.join(KEY_FILE)).unwrap();
        assert_eq!(apply_restore(&to).unwrap(), Some(aside.clone()));
        assert!(aside.join(KEY_FILE).is_file());
        let keys = secure::load_keys(&to).unwrap();
        assert!(Store::open(&to.join(DATABASE_FILE), &keys.database).is_ok());
    }

    #[test]
    fn an_unfinished_unpack_is_removed_and_nothing_changes() {
        let (dir, _store) = data_folder();
        fs::create_dir_all(dir.join(STAGING).join(MEETINGS)).unwrap();
        fs::write(dir.join(STAGING).join(DATABASE_FILE), b"half").unwrap();
        assert_eq!(apply_restore(&dir).unwrap(), None);
        assert!(!dir.join(STAGING).exists());
        assert!(dir.join(DATABASE_FILE).is_file());
    }

    #[test]
    fn a_called_off_restore_leaves_the_data_alone() {
        let (from, store) = data_folder();
        let backup = backup_of(&from, &store);
        let (to, other) = data_folder();
        drop(other);
        let key = fs::read(to.join(KEY_FILE)).unwrap();
        prepare_restore(&backup, PASSPHRASE, &to).unwrap();
        cancel_restore(&to).unwrap();
        assert!(!restore_waiting(&to));
        assert_eq!(apply_restore(&to).unwrap(), None);
        assert_eq!(fs::read(to.join(KEY_FILE)).unwrap(), key);
    }

    #[test]
    fn a_backup_that_fails_leaves_an_older_one_with_its_name_alone() {
        let (dir, store) = data_folder();
        let target = backup_of(&dir, &store);
        let good = fs::read(&target).unwrap();
        // Audio that can't be read, so this backup fails part way.
        let blocked = dir.join(MEETINGS).join("8").join("mic.enc");
        fs::create_dir_all(&blocked).unwrap();
        assert!(
            create_with(
                &target,
                PASSPHRASE,
                &dir,
                &|path, key| store.export_encrypted(path, key),
                TEST_COST,
            )
            .is_err()
        );
        assert_eq!(fs::read(&target).unwrap(), good);
        assert!(!with_suffix(&target, ".teil").exists());
    }

    #[test]
    fn a_wrong_passphrase_is_named_and_leaves_nothing_behind() {
        let (from, store) = data_folder();
        let backup = backup_of(&from, &store);
        let to = crate::test_support::temp_dir();
        let error = prepare_restore(&backup, "eine ganz andere", &to).unwrap_err();
        assert!(
            format!("{error:#}").contains("Passphrase stimmt nicht"),
            "{error:#}"
        );
        assert!(!to.join(STAGING).exists());
    }

    #[test]
    fn a_cut_off_or_changed_backup_doesnt_restore() {
        let (from, store) = data_folder();
        let backup = backup_of(&from, &store);
        let bytes = fs::read(&backup).unwrap();
        let to = crate::test_support::temp_dir();

        fs::write(&backup, &bytes[..bytes.len() - 10]).unwrap();
        let error = prepare_restore(&backup, PASSPHRASE, &to).unwrap_err();
        assert!(format!("{error:#}").contains("abgeschnitten"), "{error:#}");

        let mut changed = bytes.clone();
        let middle = changed.len() / 2;
        changed[middle] ^= 1;
        fs::write(&backup, &changed).unwrap();
        assert!(prepare_restore(&backup, PASSPHRASE, &to).is_err());

        let mut longer = bytes.clone();
        longer.extend_from_slice(b"mehr");
        fs::write(&backup, &longer).unwrap();
        assert!(prepare_restore(&backup, PASSPHRASE, &to).is_err());
        assert!(!to.join(STAGING).exists());
    }

    #[test]
    fn a_short_passphrase_is_refused() {
        let (dir, store) = data_folder();
        let error = create_with(
            &dir.join("x.lokalschrift"),
            "kurz",
            &dir,
            &|path, key| store.export_encrypted(path, key),
            TEST_COST,
        )
        .unwrap_err();
        assert!(error.to_string().contains("mindestens"));
    }

    #[test]
    fn only_meeting_audio_names_are_unpacked() {
        assert!(valid_track("meetings/12/mic.enc"));
        assert!(valid_track("meetings/3/system_audio-2.enc"));
        assert!(!valid_track("meetings/../key.dpapi"));
        assert!(!valid_track("meetings/12/../../evil.enc"));
        assert!(!valid_track("meetings/abc/mic.enc"));
        assert!(!valid_track("meetings/12/mic.wav"));
        assert!(!valid_track("meetings/12/sub/mic.enc"));
        assert!(!valid_track("C:/meetings/12/mic.enc"));
        assert!(!valid_track("meetings\\12\\mic.enc"));
    }

    #[test]
    fn a_file_that_isnt_a_backup_says_so() {
        let dir = crate::test_support::temp_dir();
        let path = dir.join("x.lokalschrift");
        fs::write(&path, b"Hallo").unwrap();
        let error = prepare_restore(&path, PASSPHRASE, &dir).unwrap_err();
        assert!(error.to_string().contains("keine Sicherung"), "{error}");
    }

    #[test]
    fn streams_over_several_chunks_read_back_whole() {
        let header = Header {
            cost: TEST_COST,
            salt: [3; 16],
        };
        let bytes = header.bytes();
        let mut sealing = Sealing {
            output: Vec::new(),
            cipher: header.cipher(PASSPHRASE).unwrap(),
            header: bytes.clone(),
            index: 0,
            buffer: Vec::new(),
        };
        let data: Vec<u8> = (0..CHUNK_BYTES * 2 + 123).map(|i| i as u8).collect();
        sealing.write_all(&data).unwrap();
        let sealed = sealing.finish().unwrap();
        let mut opening = Opening {
            input: sealed.as_slice(),
            cipher: header.cipher(PASSPHRASE).unwrap(),
            header: bytes,
            index: 0,
            plain: Vec::new(),
            position: 0,
            finished: false,
        };
        let mut back = Vec::new();
        opening.read_to_end(&mut back).unwrap();
        assert_eq!(back, data);
        assert_eq!(opening.index, 3);
    }
}
