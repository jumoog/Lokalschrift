//! `Lokalschrift --self-test report.json [speech-file] [other-file]` checks a build works on a machine.
//!
//! The windowed exe has no console, so results go to a JSON file. Each check runs on its own, so
//! one failure still reports the rest. It opens no microphone, plays no sound, and leaves no test
//! files behind. Speech and summary checks only run with a speech file and downloaded models.

use crate::import::decode_to_track;
use crate::models::{SPEAKER_MODELS, SPEECH_BASE, SPEECH_NPU, manifest};
use crate::secure::{AudioWriter, load_keys, read_audio};
use crate::speech::{self, Speech};
use crate::store::Store;
use anyhow::{Context, Result, ensure};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

struct Report {
    path: PathBuf,
    values: Map<String, Value>,
}

impl Report {
    fn save(&self) {
        let text = serde_json::to_string_pretty(&self.values).unwrap_or_default();
        let _ = std::fs::write(&self.path, text);
    }

    fn check(&mut self, name: &str, step: impl FnOnce() -> Result<Value>) {
        let value = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(step)) {
            Ok(Ok(result)) => json!({"ok": true, "result": result}),
            Ok(Err(error)) => json!({"ok": false, "error": format!("{error:#}")}),
            Err(_) => json!({"ok": false, "error": "the check crashed"}),
        };
        self.values.insert(name.to_string(), value);
        self.save();
    }

    fn passed(&self) -> bool {
        self.values
            .values()
            .all(|v| v.get("ok").is_none_or(|ok| ok == true))
    }
}

fn encryption(workspace: &Path) -> Result<Value> {
    let folder = workspace.join("encryption");
    std::fs::create_dir_all(&folder)?;
    let keys = load_keys(&folder)?;
    ensure!(
        load_keys(&folder)? == keys,
        "the key changed between starts"
    );
    let marker = "Lokalschrift self-test marker";
    Store::open(&folder.join("test.db"), &keys.database)?.set_word(marker, marker)?;
    let raw = std::fs::read(folder.join("test.db"))?;
    ensure!(
        !raw.windows(marker.len()).any(|w| w == marker.as_bytes()),
        "the database holds plaintext"
    );
    let words = Store::open(&folder.join("test.db"), &keys.database)?.dictionary()?;
    ensure!(
        words == [(marker.to_string(), marker.to_string())],
        "the database didn't read back"
    );
    let path = folder.join("test.enc");
    let mut writer = AudioWriter::create(&path, &keys.audio)?;
    writer.write_samples(&vec![0.25; 1000])?;
    writer.close()?;
    ensure!(
        read_audio(&path, &keys.audio, true)?.len() == 1000,
        "audio didn't read back"
    );
    Ok(json!("database and audio encrypted"))
}

fn audio_devices() -> Result<Value> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let host = cpal::default_host();
    let name = |device: Option<cpal::Device>| -> Option<String> {
        device
            .and_then(|d| d.description().ok())
            .map(|d| d.name().to_string())
    };
    let output = name(host.default_output_device()).context("no audio output device")?;
    Ok(json!({"output": output, "input": name(host.default_input_device())}))
}

pub fn run(arguments: &[String]) -> i32 {
    let Some(report_path) = arguments.first() else {
        return 2;
    };
    let workspace =
        std::env::temp_dir().join(format!("lokalschrift-self-test-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&workspace);
    let mut report = Report {
        path: PathBuf::from(report_path),
        values: Map::new(),
    };
    report.values.insert("packaged".to_string(), json!(true));
    let runtime = crate::runtime::runtime_dir();

    report.check("runtime", || {
        let dir = runtime.as_ref().map_err(|e| anyhow::anyhow!("{e}"))?;
        crate::runtime::prepare(dir)?;
        Ok(json!(dir.display().to_string()))
    });
    report.check("openvino_devices", || {
        let core = openvino::Core::new().map_err(|e| anyhow::anyhow!("{e}"))?;
        let devices = core.available_devices()?;
        Ok(json!(
            devices
                .iter()
                .map(|d| d.as_ref().to_string())
                .collect::<Vec<_>>()
        ))
    });
    report.check("audio", audio_devices);
    report.check("windows_hello", || {
        Ok(json!(crate::unlock::hello_available()?))
    });
    report.check("audio_sessions", || {
        Ok(json!(crate::detect::AudioSessions::new()?.uses()?.len()))
    });
    report.check("interface", || {
        ensure!(
            crate::shell::windows_can_be_created(),
            "windows can't be created"
        );
        Ok(json!("built"))
    });
    report.check("hotkey", || {
        Ok(json!(format!("{} keys", crate::hotkey::HOTKEYS.len())))
    });
    report.check("encryption", || encryption(&workspace));
    report.check("language_model_runtime", || {
        crate::llm::load_library(runtime.as_ref().map_err(|e| anyhow::anyhow!("{e}"))?)?;
        Ok(json!("loaded"))
    });
    report.check("speaker_runtime", || {
        crate::diarize::check_library(runtime.as_ref().map_err(|e| anyhow::anyhow!("{e}"))?)?;
        Ok(json!("loaded"))
    });

    if let Some(speech_file) = arguments.get(1) {
        let data_dir = crate::data_dir();
        let models_dir = data_dir
            .as_ref()
            .map(|d| d.join("models"))
            .unwrap_or_else(|_| workspace.join("models"));
        let key = [9u8; 32];
        let decoded = workspace.join("speech.enc");
        report.check("decode", || {
            decode_to_track(Path::new(speech_file), &decoded, &key)?;
            Ok(json!(read_audio(&decoded, &key, true)?.len()))
        });
        let samples = read_audio(&decoded, &key, false).unwrap_or_default();
        report.check("transcribe", || {
            let device = speech::best_device();
            let mut folder = PathBuf::new();
            let names: Vec<&str> = SPEECH_BASE
                .iter()
                .chain(if device == "NPU" {
                    SPEECH_NPU.iter()
                } else {
                    [].iter()
                })
                .copied()
                .collect();
            for name in names {
                folder = manifest::SPEECH.fetch(&models_dir, name, &mut |_, _| {})?;
            }
            let mut model = Speech::load(&folder, &device, &data_dir_cache())?;
            let first = model.transcribe(&samples)?;
            let again = model.transcribe(&samples)?;
            Ok(json!({
                "device": device,
                "audio_seconds": samples.len() as f64 / 16_000.0,
                "seconds": again.duration.as_secs_f64(),
                "text": first.text,
            }))
        });
        report.check("diarize", || {
            let runtime = runtime.as_ref().map_err(|e| anyhow::anyhow!("{e}"))?;
            let mut diarizer = crate::diarize::Diarizer::load(
                runtime,
                &models_dir,
                &SPEAKER_MODELS[0],
                &mut |_, _| {},
            )?;
            let turns = diarizer.turns(&samples, Some(2), &mut |_| {})?;
            // Auto is what people get unless they choose, and it also compares voices.
            let auto = diarizer.turns(&samples, None, &mut |_| {})?;
            let mut people: Vec<&str> = auto.iter().map(|t| t.speaker.as_str()).collect();
            people.sort_unstable();
            people.dedup();
            Ok(json!({
                "turns": turns
                    .iter()
                    .map(|t| json!([t.speaker, t.start, t.end]))
                    .collect::<Vec<_>>(),
                "auto_speakers": people.len(),
            }))
        });
        report.check("summarize", || {
            if !manifest::LLM.is_present(&models_dir) {
                return Ok(json!({"skipped": "the language model isn't downloaded"}));
            }
            let runtime = runtime.as_ref().map_err(|e| anyhow::anyhow!("{e}"))?;
            let folder = manifest::LLM.fetch_all(&models_dir, &mut |_, _| {})?;
            let device = speech::best_device();
            let mut model = crate::llm::Summarizer::new(
                runtime,
                &folder,
                &workspace.join("llm_cache"),
                &device,
            )?;
            let lines = ["Speaker 1: Wir verschieben den Termin auf den 6. Mai.".to_string()];
            let text = model.summarize(&lines, &mut |_| {})?;
            Ok(json!({"device": device, "text": text}))
        });
    }
    if let Some(other) = arguments.get(2) {
        report.check("decode_other", || {
            let key = [9u8; 32];
            let target = workspace.join("other.enc");
            decode_to_track(Path::new(other), &target, &key)?;
            Ok(json!(
                read_audio(&target, &key, true)?.len() as f64 / 16_000.0
            ))
        });
    }
    let passed = report.passed();
    report.values.insert("passed".to_string(), json!(passed));
    report.save();
    let _ = std::fs::remove_dir_all(&workspace);
    i32::from(!passed)
}

fn data_dir_cache() -> PathBuf {
    crate::data_dir()
        .map(|d| d.join("ov_cache"))
        .unwrap_or_else(|_| std::env::temp_dir().join("lokalschrift-ov-cache"))
}
