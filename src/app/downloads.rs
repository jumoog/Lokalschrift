//! Downloading models from Settings, ahead of their first use.

use super::workers::download_status;
use super::*;
use crate::models::{ModelSet, SEGMENTATION_FILE, SPEECH_BASE, SPEECH_NPU, SpeakerModel, manifest};
use crate::settings::chosen_speaker_model;

/// The models Settings offers to download ahead of their first use, each as what it's needed for.
#[derive(PartialEq, Eq, Hash, Clone, Copy, Debug)]
pub enum ModelPack {
    Parakeet,
    Whisper,
    Speakers,
    Language,
}

pub const MODEL_PACKS: [ModelPack; 4] = [
    ModelPack::Parakeet,
    ModelPack::Whisper,
    ModelPack::Speakers,
    ModelPack::Language,
];

impl ModelPack {
    pub fn label(self) -> &'static str {
        match self {
            ModelPack::Parakeet => "Parakeet",
            ModelPack::Whisper => "Whisper turbo",
            ModelPack::Speakers => "Sprechertrennung",
            ModelPack::Language => "Qwen3-8B",
        }
    }

    /// Its files. Parakeet's full-precision encoder is among them only with `npu`, as only the NPU
    /// uses it.
    fn files(self, speaker: &SpeakerModel, npu: bool) -> Vec<(&'static ModelSet, &'static str)> {
        let all =
            |set: &'static ModelSet| set.files.iter().map(move |file| (set, file.name)).collect();
        match self {
            ModelPack::Parakeet => {
                let npu_files = if npu { &SPEECH_NPU[..] } else { &[] };
                SPEECH_BASE
                    .iter()
                    .chain(npu_files)
                    .map(|&name| (&manifest::SPEECH, name))
                    .collect()
            }
            ModelPack::Whisper => all(&manifest::WHISPER),
            ModelPack::Speakers => vec![
                (&manifest::SEGMENTATION, SEGMENTATION_FILE),
                (&manifest::EMBEDDING, speaker.file),
            ],
            ModelPack::Language => all(&manifest::LLM),
        }
    }

    pub fn size(self, speaker: &SpeakerModel, npu: bool) -> u64 {
        self.files(speaker, npu)
            .iter()
            .map(|(set, name)| set.size(name))
            .sum()
    }

    pub fn is_present(self, models_dir: &Path, speaker: &SpeakerModel, npu: bool) -> bool {
        self.files(speaker, npu)
            .iter()
            .all(|(set, name)| set.has(models_dir, name))
    }
}

/// Download models in the background, one after another so that the first is usable soonest.
/// Any already being downloaded are left to that download. Progress and problems show in the
/// window through `UiState`.
pub fn download_models(shared: &Arc<Shared>, packs: &[ModelPack]) {
    let packs: Vec<ModelPack> = {
        let mut ui = shared.ui_state();
        let packs: Vec<ModelPack> = packs
            .iter()
            .copied()
            .filter(|pack| !ui.downloads.contains_key(pack))
            .collect();
        for &pack in &packs {
            ui.downloads
                .insert(pack, "Wartet auf den Download…".to_string());
            ui.download_notes.remove(&pack);
        }
        packs
    };
    if packs.is_empty() {
        return;
    }
    shared.request_repaint();
    let thread_shared = Arc::clone(shared);
    let thread_packs = packs.clone();
    let started = std::thread::Builder::new()
        .name("download".into())
        .spawn(move || {
            let shared = thread_shared;
            for pack in thread_packs {
                let result = guarded(|| download_pack(&shared, pack));
                let mut ui = shared.ui_state();
                ui.downloads.remove(&pack);
                if let Err(error) = result {
                    crate::log::error(&format!("downloading {pack:?} failed"));
                    ui.download_notes
                        .insert(pack, format!("Der Download ist fehlgeschlagen: {error}"));
                }
                drop(ui);
                shared.touch();
            }
        });
    if started.is_err() {
        let mut ui = shared.ui_state();
        for pack in packs {
            ui.downloads.remove(&pack);
            ui.download_notes
                .insert(pack, "Der Download konnte nicht starten.".to_string());
        }
    }
}

fn download_pack(shared: &Shared, pack: ModelPack) -> Result<()> {
    let speaker = chosen_speaker_model(&shared.store());
    // Asked here rather than taken from the window, as the speech model may not have loaded yet.
    let npu = pack == ModelPack::Parakeet && speech::best_device() == "NPU";
    let missing: Vec<_> = pack
        .files(speaker, npu)
        .into_iter()
        .filter(|(set, name)| !set.has(&shared.models_dir, name))
        .collect();
    let total: u64 = missing.iter().map(|(set, name)| set.size(name)).sum();
    let mut before = 0;
    for (set, name) in missing {
        let mut report = |done: u64, _: u64| {
            let status = download_status(pack.label(), before + done, total);
            let mut ui = shared.ui_state();
            // Only a new percentage is worth drawing the window again for.
            if ui.downloads.get(&pack) != Some(&status) {
                ui.downloads.insert(pack, status);
                drop(ui);
                shared.request_repaint();
            }
        };
        set.fetch(&shared.models_dir, name, &mut report)?;
        before += set.size(name);
    }
    Ok(())
}
