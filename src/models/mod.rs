//! Model downloads, pinned to exact versions and checked against known hashes.
//!
//! Once a file is in place, no network request is made for it, so Lokalschrift works offline after setup.
//! Files already downloaded by earlier versions of Lokalschrift are reused rather than fetched again.

pub mod manifest;

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};

/// Files some thread is fetching right now. A download from Settings can meet one a meeting started,
/// and two threads writing one partial file would spoil it.
static FETCHING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static FETCHED: Condvar = Condvar::new();

/// The right to fetch one file, given back when dropped.
struct Claim(PathBuf);

impl Claim {
    /// Wait until no other thread fetches `target`, then claim it.
    fn take(target: &Path) -> Claim {
        let mut fetching = FETCHING.lock().unwrap_or_else(|e| e.into_inner());
        while fetching.iter().any(|path| path == target) {
            fetching = FETCHED.wait(fetching).unwrap_or_else(|e| e.into_inner());
        }
        fetching.push(target.to_path_buf());
        Claim(target.to_path_buf())
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        let mut fetching = FETCHING.lock().unwrap_or_else(|e| e.into_inner());
        fetching.retain(|path| *path != self.0);
        FETCHED.notify_all();
    }
}

pub struct ModelFile {
    pub name: &'static str,
    pub sha256: &'static str,
    pub size: u64,
}

pub struct ModelSet {
    pub repo: &'static str,
    pub revision: &'static str,
    pub files: &'static [ModelFile],
}

/// Files the speech model needs on any device.
pub const SPEECH_BASE: [&str; 4] = [
    "config.json",
    "vocab.txt",
    "decoder_joint-model.int8.onnx",
    "encoder-model.int8.onnx",
];
/// The full-precision encoder, which only the NPU uses.
pub const SPEECH_NPU: [&str; 2] = ["encoder-model.onnx", "encoder-model.onnx.data"];
pub const SEGMENTATION_FILE: &str = "model.onnx";

/// A model that turns speech into text.
pub struct SpeechModel {
    pub key: &'static str,
    pub label: &'static str,
    pub note: &'static str,
}

/// The first is the default. Measured on FLEURS's 363 German sentences, 76 minutes, both on the NPU.
pub const SPEECH_MODELS: [SpeechModel; 2] = [
    SpeechModel {
        key: "parakeet",
        label: "Parakeet (schnell)",
        note: "Im Test 6,2 % falsche Wörter, für eine Minute Sprache etwa 1 Sekunde.",
    },
    SpeechModel {
        key: "whisper",
        label: "Whisper turbo (genauer)",
        note: "Im Test 5,1 % falsche Wörter, aber etwa sechsmal so langsam. Lädt einmal 0,8 GB herunter, und der erste Start dauert einige Minuten.",
    },
];

/// The speech model with this key, or the default for a key this version doesn't know.
pub fn speech_model(key: &str) -> &'static SpeechModel {
    // Parakeet is first, so that's what Lokalschrift uses until something else is chosen.
    SPEECH_MODELS
        .iter()
        .find(|model| model.key == key)
        .unwrap_or(&SPEECH_MODELS[0])
}

/// A model that tells voices apart, and the settings that suit it, since each scores differently.
pub struct SpeakerModel {
    pub key: &'static str,
    pub label: &'static str,
    pub note: &'static str,
    pub file: &'static str,
    /// Higher means fewer speakers from the first step, which sees a second or two at a time.
    pub cluster_threshold: f32,
    /// Voice prints at least this alike are one person.
    pub same_voice: f32,
    /// Voice prints from different meetings at least this alike are worth suggesting as one person. Lower
    /// than `same_voice` for some models, as another day or line makes one person less alike, and a wrong
    /// suggestion only costs a click. On made-up voices made to sound like another line and room, one
    /// person stayed at 0.92 to 0.95 with ERes2Net and TitaNet and 0.77 to 0.93 with CAM++, and others
    /// reached up to 0.49, 0.44 and 0.66. With TitaNet, a real voice was 0.68 to 0.74 from a meeting on
    /// another line.
    pub recognize_voice: f32,
}

/// The first is the default. Settings were chosen on real and synthetic German and English recordings
/// with two or three people.
pub const SPEAKER_MODELS: [SpeakerModel; 3] = [
    // Different people measured up to 0.48, and parts of one person mostly 0.7 and up. Anything from
    // 0.5 to 0.7 gave the right count on every recording that had a right answer.
    SpeakerModel {
        key: "eres2net",
        label: "ERes2Net (empfohlen)",
        note: "Im Test am zuverlässigsten.",
        file: "3dspeaker_speech_eres2net_sv_en_voxceleb_16k.onnx",
        cluster_threshold: 0.9,
        same_voice: 0.6,
        recognize_voice: 0.6,
    },
    // Only 0.7 was right on all of them: below it three voices became two, and above it two people
    // became three.
    SpeakerModel {
        key: "titanet",
        label: "TitaNet Large",
        note: "Ähnliche Ergebnisse im Test, aber mit weniger Spielraum für Fehler. Lädt bei der nächsten Nutzung etwa 100 MB herunter.",
        file: "nemo_en_titanet_large.onnx",
        cluster_threshold: 0.7,
        same_voice: 0.7,
        recognize_voice: 0.6,
    },
    // No setting was right on all of them. This one at least found two people in the long meeting,
    // though with very different speaking times from the other models, even with the count forced.
    SpeakerModel {
        key: "campplus",
        label: "CAM++ (schneller)",
        note: "Etwa doppelt so schnell, irrt sich aber oft darin, wie viele Personen es sind und wer was gesagt hat. Lädt bei der nächsten Nutzung etwa 30 MB herunter.",
        file: "3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx",
        cluster_threshold: 0.9,
        same_voice: 0.7,
        recognize_voice: 0.7,
    },
];

/// The model with this key, or the default for a key this version doesn't know.
pub fn speaker_model(key: &str) -> &'static SpeakerModel {
    SPEAKER_MODELS
        .iter()
        .find(|model| model.key == key)
        .unwrap_or(&SPEAKER_MODELS[0])
}

impl ModelSet {
    fn folder(&self, root: &Path) -> PathBuf {
        root.join(self.repo.replace('/', "--")).join(self.revision)
    }

    fn file(&self, name: &str) -> Result<&ModelFile> {
        self.files
            .iter()
            .find(|f| f.name == name)
            .with_context(|| format!("{name} steht nicht in der Modellliste"))
    }

    pub fn is_present(&self, root: &Path) -> bool {
        self.files.iter().all(|f| self.has_file(root, f))
    }

    /// Whether this one file is here, so that fetching it needs no network.
    pub fn has(&self, root: &Path, name: &str) -> bool {
        self.file(name).is_ok_and(|f| self.has_file(root, f))
    }

    fn has_file(&self, root: &Path, file: &ModelFile) -> bool {
        is_in_place(&self.folder(root).join(file.name), file.size)
            || earlier_cache(self, file).is_some()
    }

    /// The size of the named file, or 0 for one that isn't listed.
    pub fn size(&self, name: &str) -> u64 {
        self.file(name).map_or(0, |f| f.size)
    }

    /// Fetch one file if needed, and return its folder.
    pub fn fetch(
        &self,
        root: &Path,
        name: &str,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<PathBuf> {
        let file = self.file(name)?;
        let folder = self.folder(root);
        let target = folder.join(name);
        if is_in_place(&target, file.size) {
            return Ok(folder);
        }
        let _claim = Claim::take(&target);
        // Another thread may have finished it while this one waited.
        if is_in_place(&target, file.size) {
            return Ok(folder);
        }
        fs::create_dir_all(&folder)?;
        let partial = target.with_extension(format!(
            "{}.partial",
            target.extension().and_then(|e| e.to_str()).unwrap_or("")
        ));
        if let Some(earlier) = earlier_cache(self, file) {
            // A hard link takes no extra disk space. Across drives, it has to be a copy.
            let _ = fs::remove_file(&partial);
            if fs::hard_link(&earlier, &partial).is_err() {
                fs::copy(&earlier, &partial)?;
            }
        } else {
            download(self, file, &partial, progress)?;
        }
        check_hash(&partial, file)?;
        fs::rename(&partial, &target)?;
        Ok(folder)
    }

    pub fn fetch_all(&self, root: &Path, progress: &mut dyn FnMut(u64, u64)) -> Result<PathBuf> {
        let mut folder = self.folder(root);
        for file in self.files {
            folder = self.fetch(root, file.name, progress)?;
        }
        Ok(folder)
    }
}

fn is_in_place(path: &Path, size: u64) -> bool {
    fs::metadata(path).map(|m| m.len() == size).unwrap_or(false)
}

/// The file in the Hugging Face cache that the Python versions of Lokalschrift used, if it's there.
fn earlier_cache(set: &ModelSet, file: &ModelFile) -> Option<PathBuf> {
    let hub = std::env::var_os("HF_HOME")
        .map(PathBuf::from)
        .map(|home| home.join("hub"))
        .or_else(|| {
            std::env::var_os("USERPROFILE").map(|home| {
                PathBuf::from(home)
                    .join(".cache")
                    .join("huggingface")
                    .join("hub")
            })
        })?;
    let path = hub
        .join(format!("models--{}", set.repo.replace('/', "--")))
        .join("snapshots")
        .join(set.revision)
        .join(file.name);
    is_in_place(&path, file.size).then_some(path)
}

/// A client for HTTPS through Windows' own TLS, the one Lokalschrift is built with. ureq's default would ask
/// for rustls, which isn't built in, and ureq stops the whole thread with a panic over that.
pub fn https_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .build(),
        )
        .build()
        .into()
}

fn download(
    set: &ModelSet,
    file: &ModelFile,
    partial: &Path,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    let url = format!(
        "https://huggingface.co/{}/resolve/{}/{}",
        set.repo, set.revision, file.name
    );
    let have = fs::metadata(partial).map(|m| m.len()).unwrap_or(0);
    // A crash can leave a finished download behind. Asking for what comes after its end would get a
    // refusal every time, so it goes straight to the hash check, which removes it if it's bad.
    if have == file.size {
        return Ok(());
    }
    if have > file.size {
        fs::remove_file(partial)?;
    }
    let have = if have > file.size { 0 } else { have };
    let mut request = https_agent().get(&url).header("User-Agent", "Lokalschrift");
    if have > 0 {
        request = request.header("Range", &format!("bytes={have}-"));
    }
    let response = request
        .call()
        .with_context(|| format!("{} konnte nicht heruntergeladen werden", file.name))?;
    let resuming = response.status().as_u16() == 206;
    let mut output = if resuming {
        OpenOptions::new().append(true).open(partial)?
    } else {
        File::create(partial)?
    };
    let mut written = if resuming { have } else { 0 };
    let mut reader = response.into_body().into_reader();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let count = reader
            .read(&mut buffer)
            .with_context(|| format!("der Download von {} ist fehlgeschlagen", file.name))?;
        if count == 0 {
            break;
        }
        output.write_all(&buffer[..count])?;
        written += count as u64;
        progress(written, file.size);
    }
    output.flush()?;
    Ok(())
}

pub fn hash_hex(path: &Path) -> Result<String> {
    let mut hasher = Sha256::new();
    let mut input = File::open(path)?;
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn check_hash(path: &Path, file: &ModelFile) -> Result<()> {
    if hash_hex(path)? != file.sha256 {
        let _ = fs::remove_file(path);
        bail!(
            "{} hat die Integritätsprüfung nicht bestanden und wurde verworfen",
            file.name
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server that takes the connection and hangs up, so that the TLS step has run when it fails.
    #[test]
    fn https_fails_as_an_error_rather_than_stopping_the_thread() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                drop(stream);
            }
        });
        let outcome = std::panic::catch_unwind(|| {
            https_agent()
                .get(&format!("https://127.0.0.1:{port}/"))
                .call()
                .is_err()
        });
        server.join().unwrap();
        assert_eq!(outcome.ok(), Some(true), "an error, not a panic");
    }

    #[test]
    fn recognizing_a_voice_stays_between_what_was_measured() {
        // The most alike two different people were, and the least alike one person was.
        for (key, others, same) in [
            ("eres2net", 0.49, 0.92),
            ("titanet", 0.44, 0.68),
            ("campplus", 0.66, 0.77),
        ] {
            let threshold = speaker_model(key).recognize_voice;
            assert!(others < threshold && threshold < same, "{key}: {threshold}");
        }
    }
    use crate::test_support::temp_dir;

    const SET: ModelSet = ModelSet {
        repo: "someone/nothing",
        revision: "abc",
        files: &[ModelFile {
            // SHA-256 of "hallo"
            name: "a.txt",
            sha256: "d3751d33f9cd5049c4af2b462735457e4d3baf130bcbb87f389e349fbaeb20b9",
            size: 5,
        }],
    };

    #[test]
    fn hashes_are_checked() {
        let path = temp_dir().join("a.txt");
        fs::write(&path, "hallo").unwrap();
        check_hash(&path, &SET.files[0]).unwrap();
        fs::write(&path, "HALLO").unwrap();
        assert!(check_hash(&path, &SET.files[0]).is_err());
        assert!(!path.exists());
    }

    #[test]
    fn a_file_in_place_needs_no_network() {
        let root = temp_dir();
        let folder = SET.folder(&root);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("a.txt"), "hallo").unwrap();
        assert!(SET.is_present(&root));
        assert_eq!(SET.fetch(&root, "a.txt", &mut |_, _| {}).unwrap(), folder);
    }

    #[test]
    fn a_finished_download_left_by_a_crash_needs_no_network() {
        let root = temp_dir();
        let folder = SET.folder(&root);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("a.txt.partial"), "hallo").unwrap();
        SET.fetch(&root, "a.txt", &mut |_, _| {}).unwrap();
        assert_eq!(fs::read(folder.join("a.txt")).unwrap(), b"hallo");
        assert!(!folder.join("a.txt.partial").exists());
    }

    #[test]
    fn a_wrong_sized_file_doesnt_count() {
        let root = temp_dir();
        let folder = SET.folder(&root);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("a.txt"), "hal").unwrap();
        assert!(!SET.is_present(&root));
    }

    #[test]
    fn every_listed_file_has_a_full_hash() {
        for set in [
            &manifest::SPEECH,
            &manifest::SEGMENTATION,
            &manifest::EMBEDDING,
            &manifest::LLM,
        ] {
            assert_eq!(set.revision.len(), 40);
            assert!(set.files.iter().all(|f| f.sha256.len() == 64 && f.size > 0));
        }
        for name in SPEECH_BASE.iter().chain(&SPEECH_NPU) {
            manifest::SPEECH.file(name).unwrap();
        }
    }

    #[test]
    fn every_speaker_model_can_be_downloaded_and_found() {
        for model in &SPEAKER_MODELS {
            manifest::EMBEDDING.file(model.file).unwrap();
            assert_eq!(speaker_model(model.key).key, model.key);
        }
    }

    #[test]
    fn an_unknown_speaker_model_means_the_default() {
        assert_eq!(speaker_model("from a later version").key, "eres2net");
        assert_eq!(speaker_model("").key, "eres2net");
        assert_eq!(speech_model("").key, "parakeet");
        assert_eq!(speech_model("from a later version").key, "parakeet");
        assert_eq!(speech_model("whisper").key, "whisper");
    }
}
