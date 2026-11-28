//! Who spoke when: pyannote segmentation and speaker embeddings through sherpa-onnx's C API, on the CPU.

use crate::audio_math::SAMPLE_RATE;
use crate::meetings::{
    MIN_SPEAKER_SECONDS, Turn, UNASSIGNED, VoicePrint, merge_by_voice, rename_speakers,
    set_fragments_aside,
};
use crate::models::{SEGMENTATION_FILE, SpeakerModel, manifest};
use anyhow::{Context, Result, ensure};
use libloading::{Library, Symbol};
use std::ffi::{CString, c_char, c_void};
use std::path::Path;

const THREADS: i32 = 4;
/// How much of each speaker goes into their voice print.
pub const VOICE_PRINT_SECONDS: f64 = 120.0;
/// A print averages windows of this length. The model's memory grows with what it hears at once.
const VOICE_WINDOW_SECONDS: usize = 10;
/// A window shorter than this says little, unless it's all there is.
const MIN_VOICE_WINDOW_SECONDS: usize = 2;
/// Everything used from the library, so that a build can check it has them without any models.
const SYMBOLS: [&[u8]; 18] = [
    b"SherpaOnnxCreateOfflineSpeakerDiarization\0",
    b"SherpaOnnxDestroyOfflineSpeakerDiarization\0",
    b"SherpaOnnxOfflineSpeakerDiarizationSetConfig\0",
    b"SherpaOnnxOfflineSpeakerDiarizationProcessWithCallback\0",
    b"SherpaOnnxOfflineSpeakerDiarizationResultGetNumSegments\0",
    b"SherpaOnnxOfflineSpeakerDiarizationResultSortByStartTime\0",
    b"SherpaOnnxOfflineSpeakerDiarizationDestroySegment\0",
    b"SherpaOnnxOfflineSpeakerDiarizationDestroyResult\0",
    b"SherpaOnnxCreateSpeakerEmbeddingExtractor\0",
    b"SherpaOnnxDestroySpeakerEmbeddingExtractor\0",
    b"SherpaOnnxSpeakerEmbeddingExtractorDim\0",
    b"SherpaOnnxSpeakerEmbeddingExtractorCreateStream\0",
    b"SherpaOnnxOnlineStreamAcceptWaveform\0",
    b"SherpaOnnxOnlineStreamInputFinished\0",
    b"SherpaOnnxSpeakerEmbeddingExtractorIsReady\0",
    b"SherpaOnnxSpeakerEmbeddingExtractorComputeEmbedding\0",
    b"SherpaOnnxSpeakerEmbeddingExtractorDestroyEmbedding\0",
    b"SherpaOnnxDestroyOnlineStream\0",
];

#[repr(C)]
#[derive(Clone, Copy)]
struct PyannoteConfig {
    model: *const c_char,
    window_shift_ratio: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct SegmentationConfig {
    pyannote: PyannoteConfig,
    num_threads: i32,
    debug: i32,
    provider: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct EmbeddingConfig {
    model: *const c_char,
    num_threads: i32,
    debug: i32,
    provider: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ClusteringConfig {
    num_clusters: i32,
    threshold: f32,
    compute_confidence: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct DiarizationConfig {
    segmentation: SegmentationConfig,
    embedding: EmbeddingConfig,
    clustering: ClusteringConfig,
    min_duration_on: f32,
    min_duration_off: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Segment {
    start: f32,
    end: f32,
    speaker: i32,
    confidence: f32,
}

type Progress = unsafe extern "C" fn(i32, i32, *mut c_void) -> i32;

/// Loads the sherpa-onnx library from the runtime folder.
pub fn load_library(runtime: &Path) -> Result<Library> {
    // With another onnxruntime.dll, such as the one in System32, sherpa-onnx crashes the program.
    let foreign = || {
        // Where it came from only as Windows' folder or not: a full path could name the user.
        let in_windows = match (
            crate::runtime::loaded_from(ONNXRUNTIME),
            std::env::var_os("SystemRoot"),
        ) {
            (Some(loaded), Some(windows)) => loaded
                .to_string_lossy()
                .to_lowercase()
                .starts_with(&windows.to_string_lossy().to_lowercase()),
            _ => false,
        };
        crate::log::error(if in_windows {
            "a different onnxruntime.dll is loaded, from the Windows folder"
        } else {
            "a different onnxruntime.dll is loaded, from another folder"
        });
        anyhow::anyhow!(
            "die Sprechertrennung konnte nicht geladen werden, weil schon eine andere onnxruntime.dll geladen ist. Starte Lokalschrift neu."
        )
    };
    if !crate::runtime::is_ours(runtime, ONNXRUNTIME) {
        return Err(foreign());
    }
    let library = crate::runtime::load(runtime, "sherpa-onnx-c-api.dll")
        .context("die Sprechertrennung konnte nicht geladen werden")?;
    if !crate::runtime::is_ours(runtime, ONNXRUNTIME) {
        return Err(foreign());
    }
    Ok(library)
}

const ONNXRUNTIME: &str = "onnxruntime.dll";

/// Whether the library has everything Lokalschrift uses from it, for checking a build works.
pub fn check_library(runtime: &Path) -> Result<()> {
    let library = load_library(runtime)?;
    for symbol in SYMBOLS {
        // SAFETY: the symbol is only looked up, not called.
        unsafe { library.get::<*const c_void>(symbol) }.with_context(|| {
            format!(
                "der Sprechertrennung fehlt {}",
                String::from_utf8_lossy(symbol)
            )
        })?;
    }
    Ok(())
}

fn add_unit_vector(sum: &mut [f32], values: &[f32]) {
    let length = values.iter().map(|v| v * v).sum::<f32>().sqrt();
    if length > 1e-9 {
        for (total, value) in sum.iter_mut().zip(values) {
            *total += value / length;
        }
    }
}

pub struct Diarizer {
    library: Library,
    handle: *const c_void,
    config: DiarizationConfig,
    same_voice: f32,
    /// Which model this is, so that a change of setting can be noticed.
    pub model_key: &'static str,
    _strings: Vec<CString>,
}

impl Diarizer {
    /// Get the models if they aren't here yet, then load them.
    pub fn load(
        runtime: &Path,
        models: &Path,
        model: &'static SpeakerModel,
        progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Self> {
        let segmentation = manifest::SEGMENTATION.fetch(models, SEGMENTATION_FILE, progress)?;
        let embedding = manifest::EMBEDDING.fetch(models, model.file, progress)?;
        Self::new(
            runtime,
            &segmentation.join(SEGMENTATION_FILE),
            &embedding.join(model.file),
            model,
        )
    }

    /// Load from these files. `model` gives the settings, whatever `embedding` is.
    pub fn new(
        runtime: &Path,
        segmentation: &Path,
        embedding: &Path,
        model: &'static SpeakerModel,
    ) -> Result<Self> {
        let library = load_library(runtime)?;
        let provider = CString::new("cpu")?;
        let segmentation = CString::new(segmentation.to_string_lossy().as_bytes())?;
        let embedding = CString::new(embedding.to_string_lossy().as_bytes())?;
        let config = DiarizationConfig {
            segmentation: SegmentationConfig {
                pyannote: PyannoteConfig {
                    model: segmentation.as_ptr(),
                    window_shift_ratio: 0.0,
                },
                num_threads: THREADS,
                debug: 0,
                provider: provider.as_ptr(),
            },
            embedding: EmbeddingConfig {
                model: embedding.as_ptr(),
                num_threads: THREADS,
                debug: 0,
                provider: provider.as_ptr(),
            },
            clustering: ClusteringConfig {
                num_clusters: -1,
                threshold: model.cluster_threshold,
                compute_confidence: 0,
            },
            min_duration_on: 0.3,
            min_duration_off: 0.5,
        };
        // SAFETY: the signature matches sherpa-onnx's c-api.h, and the strings outlive the call.
        let handle = unsafe {
            let create: Symbol<unsafe extern "C" fn(*const DiarizationConfig) -> *const c_void> =
                library.get(b"SherpaOnnxCreateOfflineSpeakerDiarization\0")?;
            create(&config)
        };
        ensure!(
            !handle.is_null(),
            "die Modelle der Sprechertrennung konnten nicht geladen werden"
        );
        Ok(Diarizer {
            library,
            handle,
            config,
            same_voice: model.same_voice,
            model_key: model.key,
            _strings: vec![provider, segmentation, embedding],
        })
    }

    /// Find who spoke when. `num_speakers` forces the count; `None` estimates it.
    pub fn turns(
        &mut self,
        audio: &[f32],
        num_speakers: Option<i64>,
        on_progress: &mut dyn FnMut(f64),
    ) -> Result<Vec<Turn>> {
        let segments = self.segments(audio, num_speakers, on_progress)?;
        if num_speakers.is_some() {
            return Ok(segments);
        }
        let turns = set_fragments_aside(&segments, MIN_SPEAKER_SECONDS);
        let people: Vec<Turn> = turns
            .iter()
            .filter(|turn| turn.speaker != UNASSIGNED)
            .cloned()
            .collect();
        // With only one speaker there's nothing to compare.
        if people.iter().all(|turn| turn.speaker == people[0].speaker) {
            return Ok(turns);
        }
        // Too many speakers is a poor result but a usable one, after minutes of work.
        Ok(
            match self.voice_prints(audio, &people, VOICE_PRINT_SECONDS) {
                Ok(prints) => rename_speakers(&turns, &merge_by_voice(&prints, self.same_voice)),
                Err(error) => {
                    crate::log::warn(&format!("couldn't compare the speakers' voices: {error}"));
                    turns
                }
            },
        )
    }

    /// One unit-length voice print per speaker, from up to `max_seconds` of their speech spread over
    /// the recording, with how long they speak. Listening to much more of someone than a clustering
    /// step does, which sees a second or two at a time, is what makes these comparable.
    pub fn voice_prints(
        &self,
        audio: &[f32],
        turns: &[Turn],
        max_seconds: f64,
    ) -> Result<Vec<VoicePrint>> {
        let mut speakers: Vec<(String, f64)> = Vec::new();
        for turn in turns {
            let seconds = turn.end - turn.start;
            match speakers.iter_mut().find(|s| s.0 == turn.speaker) {
                Some(speaker) => speaker.1 += seconds,
                None => speakers.push((turn.speaker.clone(), seconds)),
            }
        }
        if speakers.is_empty() {
            return Ok(Vec::new());
        }
        let library = &self.library;
        // SAFETY: the signatures match c-api.h, and every pointer is checked and valid for the calls.
        unsafe {
            let create: Symbol<unsafe extern "C" fn(*const EmbeddingConfig) -> *const c_void> =
                library.get(b"SherpaOnnxCreateSpeakerEmbeddingExtractor\0")?;
            let destroy: Symbol<unsafe extern "C" fn(*const c_void)> =
                library.get(b"SherpaOnnxDestroySpeakerEmbeddingExtractor\0")?;
            let dimension: Symbol<unsafe extern "C" fn(*const c_void) -> i32> =
                library.get(b"SherpaOnnxSpeakerEmbeddingExtractorDim\0")?;
            let create_stream: Symbol<unsafe extern "C" fn(*const c_void) -> *const c_void> =
                library.get(b"SherpaOnnxSpeakerEmbeddingExtractorCreateStream\0")?;
            let accept: Symbol<unsafe extern "C" fn(*const c_void, i32, *const f32, i32)> =
                library.get(b"SherpaOnnxOnlineStreamAcceptWaveform\0")?;
            let finished: Symbol<unsafe extern "C" fn(*const c_void)> =
                library.get(b"SherpaOnnxOnlineStreamInputFinished\0")?;
            let ready: Symbol<unsafe extern "C" fn(*const c_void, *const c_void) -> i32> =
                library.get(b"SherpaOnnxSpeakerEmbeddingExtractorIsReady\0")?;
            let compute: Symbol<unsafe extern "C" fn(*const c_void, *const c_void) -> *const f32> =
                library.get(b"SherpaOnnxSpeakerEmbeddingExtractorComputeEmbedding\0")?;
            let free_print: Symbol<unsafe extern "C" fn(*const f32)> =
                library.get(b"SherpaOnnxSpeakerEmbeddingExtractorDestroyEmbedding\0")?;
            let free_stream: Symbol<unsafe extern "C" fn(*const c_void)> =
                library.get(b"SherpaOnnxDestroyOnlineStream\0")?;

            let extractor = create(&self.config.embedding);
            ensure!(
                !extractor.is_null(),
                "das Sprechermodell konnte nicht geladen werden"
            );
            let size = usize::try_from(dimension(extractor)).unwrap_or(0);
            let mut prints = Vec::with_capacity(speakers.len());
            for (speaker, total) in speakers {
                let share = (max_seconds / total.max(0.001)).min(1.0);
                let mut speech: Vec<f32> = Vec::new();
                for turn in turns.iter().filter(|t| t.speaker == speaker) {
                    let start = ((turn.start * SAMPLE_RATE as f64) as usize).min(audio.len());
                    let length = ((turn.end - turn.start) * share * SAMPLE_RATE as f64) as usize;
                    speech.extend_from_slice(&audio[start..(start + length).min(audio.len())]);
                }
                let shortest = (MIN_VOICE_WINDOW_SECONDS * SAMPLE_RATE).min(speech.len());
                let mut sum = vec![0.0f32; size];
                for window in speech.chunks(VOICE_WINDOW_SECONDS * SAMPLE_RATE) {
                    if window.len() < shortest {
                        continue;
                    }
                    let stream = create_stream(extractor);
                    if stream.is_null() {
                        continue;
                    }
                    accept(
                        stream,
                        SAMPLE_RATE as i32,
                        window.as_ptr(),
                        window.len() as i32,
                    );
                    finished(stream);
                    if ready(extractor, stream) != 0 {
                        let raw = compute(extractor, stream);
                        if !raw.is_null() {
                            let values = std::slice::from_raw_parts(raw, size);
                            add_unit_vector(&mut sum, values);
                            free_print(raw);
                        }
                    }
                    free_stream(stream);
                }
                let length = sum.iter().map(|v| v * v).sum::<f32>().sqrt();
                if length > 1e-9 {
                    sum.iter_mut().for_each(|v| *v /= length);
                    prints.push(VoicePrint {
                        speaker,
                        seconds: total,
                        print: sum,
                    });
                }
            }
            destroy(extractor);
            Ok(prints)
        }
    }

    /// For trying other settings on real recordings.
    pub fn set_threshold(&mut self, threshold: f32) {
        self.config.clustering.threshold = threshold;
    }

    /// Who spoke when, as the clustering found it.
    pub fn segments(
        &mut self,
        audio: &[f32],
        num_speakers: Option<i64>,
        on_progress: &mut dyn FnMut(f64),
    ) -> Result<Vec<Turn>> {
        unsafe extern "C" fn trampoline(done: i32, total: i32, argument: *mut c_void) -> i32 {
            if total > 0 {
                // SAFETY: `argument` is the closure reference below, valid during the call.
                let callback = unsafe { &mut *argument.cast::<&mut dyn FnMut(f64)>() };
                callback(f64::from(done) / f64::from(total));
            }
            0
        }
        self.config.clustering.num_clusters = num_speakers.map_or(-1, |n| n as i32);
        let mut callback: &mut dyn FnMut(f64) = on_progress;
        let argument = (&mut callback as *mut &mut dyn FnMut(f64)).cast::<c_void>();
        // SAFETY: the signatures match c-api.h, and every pointer is valid for the calls.
        let segments = unsafe {
            let set_config: Symbol<unsafe extern "C" fn(*const c_void, *const DiarizationConfig)> =
                self.library
                    .get(b"SherpaOnnxOfflineSpeakerDiarizationSetConfig\0")?;
            set_config(self.handle, &self.config);
            let process: Symbol<
                unsafe extern "C" fn(
                    *const c_void,
                    *const f32,
                    i32,
                    Progress,
                    *mut c_void,
                ) -> *const c_void,
            > = self
                .library
                .get(b"SherpaOnnxOfflineSpeakerDiarizationProcessWithCallback\0")?;
            let result = process(
                self.handle,
                audio.as_ptr(),
                audio.len() as i32,
                trampoline,
                argument,
            );
            ensure!(!result.is_null(), "die Sprechertrennung ist fehlgeschlagen");
            let count: Symbol<unsafe extern "C" fn(*const c_void) -> i32> = self
                .library
                .get(b"SherpaOnnxOfflineSpeakerDiarizationResultGetNumSegments\0")?;
            let sort: Symbol<unsafe extern "C" fn(*const c_void) -> *const Segment> = self
                .library
                .get(b"SherpaOnnxOfflineSpeakerDiarizationResultSortByStartTime\0")?;
            let free_segments: Symbol<unsafe extern "C" fn(*const Segment)> = self
                .library
                .get(b"SherpaOnnxOfflineSpeakerDiarizationDestroySegment\0")?;
            let free_result: Symbol<unsafe extern "C" fn(*const c_void)> = self
                .library
                .get(b"SherpaOnnxOfflineSpeakerDiarizationDestroyResult\0")?;
            let total = count(result) as usize;
            let mut turns = Vec::with_capacity(total);
            if total > 0 {
                let array = sort(result);
                for segment in std::slice::from_raw_parts(array, total) {
                    turns.push(Turn {
                        start: f64::from(segment.start),
                        end: f64::from(segment.end),
                        speaker: segment.speaker.to_string(),
                    });
                }
                free_segments(array);
            }
            free_result(result);
            turns
        };
        Ok(segments)
    }
}

impl Drop for Diarizer {
    fn drop(&mut self) {
        // SAFETY: `handle` came from the matching create call and isn't used after this.
        unsafe {
            if let Ok(destroy) = self.library.get::<unsafe extern "C" fn(*const c_void)>(
                b"SherpaOnnxDestroyOfflineSpeakerDiarization\0",
            ) {
                destroy(self.handle);
            }
        }
    }
}
