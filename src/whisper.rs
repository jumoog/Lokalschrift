//! Speech to text with Whisper large-v3-turbo, through OpenVINO GenAI's C API, as a choice next to
//! Parakeet. On FLEURS's German sentences it made 5.1 % word errors against Parakeet's 6.2 %, but took
//! about six times as long on the NPU.
//!
//! Whisper writes something for anything, such as "Vielen Dank." for silence and "Amen." for quiet
//! noise, so audio that doesn't sound like speech never reaches it.

use crate::audio_math::{SAMPLE_RATE, split_audio};
use crate::meetings::Phrase;
use crate::speech::Transcript;
use anyhow::{Context, Result, ensure};
use libloading::{Library, Symbol};
use std::ffi::{CString, c_char, c_void};
use std::path::Path;
use std::time::Instant;

/// Loudness is compared in steps of this many seconds.
const STEP_SECONDS: f64 = 0.03;
/// Speech rises and falls: its loud steps are this many times louder than its quiet ones. Silence,
/// steady noise and hum are not. On AMI's meetings, this let through all turns over a second and all
/// but 1.5 % of shorter ones, where 4 would have dropped 17 %.
const SPEECH_CONTRAST: f32 = 2.0;
/// Quieter than this (RMS) isn't anything worth writing down.
const QUIETEST_SPEECH: f32 = 0.001;
/// The longest piece given to Whisper at once, under its 30-second window.
const MAX_PIECE_SECONDS: f64 = 28.0;
/// How far back from each limit to look for a quiet point to cut at.
const SEARCH_SECONDS: usize = 3;

/// Whether this rises and falls like speech, rather than being silence, steady noise or hum.
pub fn sounds_like_speech(audio: &[f32]) -> bool {
    let step = ((STEP_SECONDS * SAMPLE_RATE as f64) as usize).max(1);
    let mut levels: Vec<f32> = audio
        .chunks(step)
        .filter(|chunk| chunk.len() == step)
        .map(|chunk| (chunk.iter().map(|v| v * v).sum::<f32>() / step as f32).sqrt())
        .collect();
    if levels.len() < 4 {
        return false;
    }
    levels.sort_by(f32::total_cmp);
    let quiet = levels[levels.len() / 10];
    let loud = levels[levels.len() * 9 / 10];
    loud >= QUIETEST_SPEECH && loud >= SPEECH_CONTRAST * quiet
}

fn check(status: i32, action: &str) -> Result<()> {
    ensure!(
        status == 0,
        "{action} ist fehlgeschlagen (OpenVINO-Status {status})"
    );
    Ok(())
}

pub struct Whisper {
    library: Library,
    pipeline: *mut c_void,
    config: *mut c_void,
    pub device: String,
}

// SAFETY: the pipeline and its settings are only used by the thread that owns this, one call at a
// time.
unsafe impl Send for Whisper {}

impl Whisper {
    /// Load the model from `dir` on `device`, keeping what's compiled for it in `cache`.
    pub fn load(runtime: &Path, dir: &Path, device: &str, cache: &Path) -> Result<Self> {
        std::fs::create_dir_all(cache)?;
        let library = crate::llm::load_library(runtime)?;
        let model_text = CString::new(dir.to_string_lossy().as_bytes())?;
        let device_text = CString::new(device)?;
        let cache_text = CString::new(cache.to_string_lossy().as_bytes())?;
        let mut pipeline: *mut c_void = std::ptr::null_mut();
        let mut config: *mut c_void = std::ptr::null_mut();
        // SAFETY: the signatures match whisper_pipeline.h and whisper_generation_config.h of GenAI
        // 2026.4.1, and every string outlives the calls.
        unsafe {
            let create: Symbol<
                unsafe extern "C" fn(
                    *const c_char,
                    *const c_char,
                    usize,
                    *mut *mut c_void,
                    ...
                ) -> i32,
            > = library.get(b"ov_genai_whisper_pipeline_create\0")?;
            check(
                create(
                    model_text.as_ptr(),
                    device_text.as_ptr(),
                    2,
                    &mut pipeline,
                    c"CACHE_DIR".as_ptr(),
                    cache_text.as_ptr(),
                ),
                "das Laden von Whisper",
            )?;
            let mut whisper = Whisper {
                library,
                pipeline,
                config: std::ptr::null_mut(),
                device: device.to_string(),
            };
            let get_config: Symbol<unsafe extern "C" fn(*const c_void, *mut *mut c_void) -> i32> =
                whisper
                    .library
                    .get(b"ov_genai_whisper_pipeline_get_generation_config\0")?;
            check(
                get_config(whisper.pipeline, &mut config),
                "das Einrichten von Whisper",
            )?;
            whisper.config = config;
            let set_text: [(&[u8], &std::ffi::CStr); 2] = [
                (
                    b"ov_genai_whisper_generation_config_set_language\0",
                    c"<|de|>",
                ),
                (
                    b"ov_genai_whisper_generation_config_set_task\0",
                    c"transcribe",
                ),
            ];
            for (name, value) in set_text {
                let set: Symbol<unsafe extern "C" fn(*mut c_void, *const c_char) -> i32> =
                    whisper.library.get(name)?;
                check(set(config, value.as_ptr()), "das Einrichten von Whisper")?;
            }
            let set_timestamps: Symbol<unsafe extern "C" fn(*mut c_void, bool) -> i32> = whisper
                .library
                .get(b"ov_genai_whisper_generation_config_set_return_timestamps\0")?;
            check(set_timestamps(config, false), "das Einrichten von Whisper")?;
            Ok(whisper)
        }
    }

    /// Transcribe mono float audio at 16 kHz. Audio that doesn't sound like speech gives no text.
    pub fn transcribe(&mut self, audio: &[f32]) -> Result<Transcript> {
        let started = Instant::now();
        let mut parts = Vec::new();
        for piece in pieces(audio) {
            // Each piece on its own, as a long turn can hold stretches of silence or hum.
            if !sounds_like_speech(piece) {
                continue;
            }
            let text = self.generate(piece).with_context(|| {
                format!(
                    "Whisper konnte {:.0} Sekunden Audio nicht verarbeiten. Versuche es noch einmal oder wähle in den Einstellungen Parakeet als Spracherkennung",
                    piece.len() as f64 / SAMPLE_RATE as f64
                )
            })?;
            if !text.is_empty() {
                parts.push(text);
            }
        }
        Ok(Transcript {
            text: parts.join(" "),
            duration: started.elapsed(),
        })
    }

    /// One piece of at most 30 seconds, which Whisper takes in a single pass.
    fn generate(&mut self, audio: &[f32]) -> Result<String> {
        let mut results: *mut c_void = std::ptr::null_mut();
        // SAFETY: the signatures match whisper_pipeline.h, and every pointer is valid for the calls.
        let text = unsafe {
            let generate: Symbol<
                unsafe extern "C" fn(
                    *mut c_void,
                    *const f32,
                    usize,
                    *const c_void,
                    *mut *mut c_void,
                ) -> i32,
            > = self.library.get(b"ov_genai_whisper_pipeline_generate\0")?;
            check(
                generate(
                    self.pipeline,
                    audio.as_ptr(),
                    audio.len(),
                    self.config,
                    &mut results,
                ),
                "Whisper",
            )?;
            let get_string: Symbol<
                unsafe extern "C" fn(*const c_void, *mut c_char, *mut usize) -> i32,
            > = self
                .library
                .get(b"ov_genai_whisper_decoded_results_get_string\0")?;
            let free: Symbol<unsafe extern "C" fn(*mut c_void)> = self
                .library
                .get(b"ov_genai_whisper_decoded_results_free\0")?;
            let mut size = 0usize;
            let sized = get_string(results, std::ptr::null_mut(), &mut size);
            let mut buffer = vec![0u8; size];
            let filled = get_string(results, buffer.as_mut_ptr().cast(), &mut size);
            free(results);
            check(sized, "das Lesen von Whispers Text")?;
            check(filled, "das Lesen von Whispers Text")?;
            let end = buffer.iter().position(|&b| b == 0).unwrap_or(buffer.len());
            String::from_utf8_lossy(&buffer[..end]).trim().to_string()
        };
        Ok(text)
    }
}

/// Reads a string from a GenAI getter that first reports its size, as `get_string` and `get_text` do.
///
/// # Safety
/// `get` must be one of those getters and `handle` a live object of the type it takes.
unsafe fn read_text(
    get: &Symbol<unsafe extern "C" fn(*const c_void, *mut c_char, *mut usize) -> i32>,
    handle: *const c_void,
) -> Result<String> {
    let mut size = 0usize;
    // SAFETY: as the caller promises; a null buffer only asks for the size.
    check(
        unsafe { get(handle, std::ptr::null_mut(), &mut size) },
        "das Lesen von Whispers Text",
    )?;
    let mut buffer = vec![0u8; size];
    // SAFETY: the buffer is as long as the size just reported.
    check(
        unsafe { get(handle, buffer.as_mut_ptr().cast(), &mut size) },
        "das Lesen von Whispers Text",
    )?;
    let end = buffer.iter().position(|&b| b == 0).unwrap_or(buffer.len());
    Ok(String::from_utf8_lossy(&buffer[..end]).trim().to_string())
}

impl Whisper {
    /// Whether Whisper writes times for its phrases. Off in Lokalschrift, which cuts long audio itself.
    /// `model_check phrases` turns it on, to measure whether those times could split a transcript by
    /// speaker.
    pub fn set_timestamps(&mut self, on: bool) -> Result<()> {
        // SAFETY: the signature matches whisper_generation_config.h, and `config` is live.
        unsafe {
            let set: Symbol<unsafe extern "C" fn(*mut c_void, bool) -> i32> = self
                .library
                .get(b"ov_genai_whisper_generation_config_set_return_timestamps\0")?;
            check(set(self.config, on), "das Einrichten von Whisper")
        }
    }

    /// The language Whisper writes, as its token such as `<|de|>`. Lokalschrift always writes German;
    /// measuring on public English recordings needs `<|en|>`.
    pub fn set_language(&mut self, token: &str) -> Result<()> {
        let token = CString::new(token)?;
        // SAFETY: the signature matches whisper_generation_config.h, and both pointers are live.
        unsafe {
            let set: Symbol<unsafe extern "C" fn(*mut c_void, *const c_char) -> i32> = self
                .library
                .get(b"ov_genai_whisper_generation_config_set_language\0")?;
            check(
                set(self.config, token.as_ptr()),
                "das Einrichten von Whisper",
            )
        }
    }

    /// A stretch of speech as phrases with their times, in seconds from its start. Cut into pieces as
    /// `transcribe` cuts it, and pieces that don't sound like speech are left out the same way.
    /// Times that can't be right, such as past the end of a piece, are held to the piece.
    pub fn transcribe_phrases(&mut self, audio: &[f32]) -> Result<Vec<Phrase>> {
        self.set_timestamps(true)?;
        let phrases = self.phrases_of_pieces(audio);
        // Dictation and the other meeting path go on without times, whatever happened.
        let off = self.set_timestamps(false);
        let phrases = phrases?;
        off?;
        Ok(phrases)
    }

    fn phrases_of_pieces(&mut self, audio: &[f32]) -> Result<Vec<Phrase>> {
        let mut found = Vec::new();
        for piece in pieces(audio) {
            if !sounds_like_speech(piece) {
                continue;
            }
            // Where this piece starts, as the pieces are slices of the same audio.
            let offset = (piece.as_ptr().addr() - audio.as_ptr().addr()) / size_of::<f32>();
            let offset = offset as f64 / SAMPLE_RATE as f64;
            let length = piece.len() as f64 / SAMPLE_RATE as f64;
            let phrases = self.phrases(piece).with_context(|| {
                format!(
                    "Whisper konnte {length:.0} Sekunden Audio nicht verarbeiten. Versuche es noch einmal oder schalte in den Einstellungen unter Meetings das Zuordnen nach dem Schreiben aus"
                )
            })?;
            for phrase in phrases {
                let start = phrase.start.clamp(0.0, length);
                let end = phrase.end.clamp(start, length);
                found.push(Phrase {
                    start: offset + start,
                    end: offset + end,
                    text: phrase.text,
                });
            }
        }
        found.sort_by(|a, b| a.start.total_cmp(&b.start));
        Ok(found)
    }

    /// One piece of at most 30 seconds, as phrases with their times. Needs `set_timestamps(true)`.
    /// A piece with text but no times comes back as one phrase over the whole piece, so that no text
    /// is lost.
    pub fn phrases(&mut self, audio: &[f32]) -> Result<Vec<Phrase>> {
        let mut results: *mut c_void = std::ptr::null_mut();
        // SAFETY: the signatures match whisper_pipeline.h of GenAI 2026.4.1, every pointer is valid
        // for the calls, and the results are freed once, after their last use.
        unsafe {
            let generate: Symbol<
                unsafe extern "C" fn(
                    *mut c_void,
                    *const f32,
                    usize,
                    *const c_void,
                    *mut *mut c_void,
                ) -> i32,
            > = self.library.get(b"ov_genai_whisper_pipeline_generate\0")?;
            let free: Symbol<unsafe extern "C" fn(*mut c_void)> = self
                .library
                .get(b"ov_genai_whisper_decoded_results_free\0")?;
            check(
                generate(
                    self.pipeline,
                    audio.as_ptr(),
                    audio.len(),
                    self.config,
                    &mut results,
                ),
                "Whisper",
            )?;
            // Read everything, then free the results whatever happened.
            let phrases = self.read_phrases(results, audio.len() as f64 / SAMPLE_RATE as f64);
            free(results);
            phrases
        }
    }

    /// The phrases in `results`.
    ///
    /// # Safety
    /// `results` must be live decoded results from this library.
    unsafe fn read_phrases(&self, results: *const c_void, length: f64) -> Result<Vec<Phrase>> {
        // SAFETY: the signatures match whisper_pipeline.h of GenAI 2026.4.1, and each chunk is freed
        // once, after its last use.
        unsafe {
            let has_chunks: Symbol<unsafe extern "C" fn(*const c_void, *mut bool) -> i32> = self
                .library
                .get(b"ov_genai_whisper_decoded_results_has_chunks\0")?;
            let count: Symbol<unsafe extern "C" fn(*const c_void, *mut usize) -> i32> = self
                .library
                .get(b"ov_genai_whisper_decoded_results_get_chunks_count\0")?;
            let chunk_at: Symbol<
                unsafe extern "C" fn(*const c_void, usize, *mut *mut c_void) -> i32,
            > = self
                .library
                .get(b"ov_genai_whisper_decoded_results_get_chunk_at\0")?;
            let free_chunk: Symbol<unsafe extern "C" fn(*mut c_void)> = self
                .library
                .get(b"ov_genai_whisper_decoded_result_chunk_free\0")?;
            let mut any = false;
            check(
                has_chunks(results, &mut any),
                "das Lesen von Whispers Zeiten",
            )?;
            let mut total = 0usize;
            if any {
                check(count(results, &mut total), "das Lesen von Whispers Zeiten")?;
            }
            if total == 0 {
                let get_string: Symbol<
                    unsafe extern "C" fn(*const c_void, *mut c_char, *mut usize) -> i32,
                > = self
                    .library
                    .get(b"ov_genai_whisper_decoded_results_get_string\0")?;
                let text = read_text(&get_string, results)?;
                return Ok(if text.is_empty() {
                    Vec::new()
                } else {
                    vec![Phrase {
                        start: 0.0,
                        end: length,
                        text,
                    }]
                });
            }
            let mut phrases = Vec::with_capacity(total);
            for index in 0..total {
                let mut chunk: *mut c_void = std::ptr::null_mut();
                check(
                    chunk_at(results, index, &mut chunk),
                    "das Lesen von Whispers Zeiten",
                )?;
                let phrase = self.read_phrase(chunk);
                free_chunk(chunk);
                phrases.push(phrase?);
            }
            Ok(phrases)
        }
    }

    /// One phrase's times and text.
    ///
    /// # Safety
    /// `chunk` must be a live chunk from this library.
    unsafe fn read_phrase(&self, chunk: *const c_void) -> Result<Phrase> {
        // SAFETY: the signatures match whisper_pipeline.h of GenAI 2026.4.1.
        unsafe {
            let start_ts: Symbol<unsafe extern "C" fn(*const c_void, *mut f32) -> i32> = self
                .library
                .get(b"ov_genai_whisper_decoded_result_chunk_get_start_ts\0")?;
            let end_ts: Symbol<unsafe extern "C" fn(*const c_void, *mut f32) -> i32> = self
                .library
                .get(b"ov_genai_whisper_decoded_result_chunk_get_end_ts\0")?;
            let get_text: Symbol<
                unsafe extern "C" fn(*const c_void, *mut c_char, *mut usize) -> i32,
            > = self
                .library
                .get(b"ov_genai_whisper_decoded_result_chunk_get_text\0")?;
            let (mut start, mut end) = (0f32, 0f32);
            check(start_ts(chunk, &mut start), "das Lesen von Whispers Zeiten")?;
            check(end_ts(chunk, &mut end), "das Lesen von Whispers Zeiten")?;
            Ok(Phrase {
                start: f64::from(start),
                end: f64::from(end),
                text: read_text(&get_text, chunk)?,
            })
        }
    }
}

/// Whisper hears 30 seconds at a time. Longer audio goes to GenAI's long-form decoding, which seeks
/// through the audio by the timestamps it writes and failed on meetings on the NPU, so a meeting's
/// long turns are cut here instead, at the quietest point near each limit, as Parakeet's are.
pub fn pieces(audio: &[f32]) -> Vec<&[f32]> {
    split_audio(
        audio,
        (MAX_PIECE_SECONDS * SAMPLE_RATE as f64) as usize,
        SEARCH_SECONDS * SAMPLE_RATE,
    )
}

impl Drop for Whisper {
    fn drop(&mut self) {
        // SAFETY: these handles came from the matching calls in `load` and aren't used after this.
        unsafe {
            if !self.config.is_null()
                && let Ok(free) = self.library.get::<unsafe extern "C" fn(*mut c_void)>(
                    b"ov_genai_whisper_generation_config_free\0",
                )
            {
                free(self.config);
            }
            if let Ok(free) = self
                .library
                .get::<unsafe extern "C" fn(*mut c_void)>(b"ov_genai_whisper_pipeline_free\0")
            {
                free(self.pipeline);
            }
        }
    }
}

/// Where the model comes from, and that it's present, is `models::manifest::WHISPER`'s business.
pub fn model_folder(
    models: &Path,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<std::path::PathBuf> {
    crate::models::manifest::WHISPER
        .fetch_all(models, progress)
        .context("Whisper konnte nicht geladen werden")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(seconds: f64, level: f32) -> Vec<f32> {
        (0..(seconds * SAMPLE_RATE as f64) as usize)
            .map(|i| level * (i as f32 * 0.07).sin())
            .collect()
    }

    /// Made-up noise that's the same every run.
    fn noise(seconds: f64, level: f32) -> Vec<f32> {
        let mut state = 12345u32;
        (0..(seconds * SAMPLE_RATE as f64) as usize)
            .map(|_| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                level * ((state >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0)
            })
            .collect()
    }

    #[test]
    fn silence_steady_noise_and_hum_are_not_speech() {
        assert!(!sounds_like_speech(&vec![0.0; 3 * SAMPLE_RATE]));
        assert!(!sounds_like_speech(&noise(3.0, 0.02)));
        assert!(!sounds_like_speech(&noise(3.0, 0.003)));
        assert!(!sounds_like_speech(&tone(3.0, 0.05)));
        assert!(!sounds_like_speech(&[]));
    }

    #[test]
    fn something_that_rises_and_falls_is_speech() {
        // Syllables: a quarter second of sound, then a quieter gap, over and over.
        let mut audio = Vec::new();
        for _ in 0..8 {
            audio.extend(tone(0.25, 0.1));
            audio.extend(noise(0.15, 0.002));
        }
        assert!(sounds_like_speech(&audio));
        // But not if all of it is nearly silent.
        let whisper: Vec<f32> = audio.iter().map(|v| v * 0.005).collect();
        assert!(!sounds_like_speech(&whisper));
    }

    #[test]
    fn long_turns_reach_whisper_in_pieces_under_its_window_and_nothing_is_lost() {
        let audio = noise(90.0, 0.1);
        let cut = pieces(&audio);
        assert!(cut.len() >= 4, "{} pieces", cut.len());
        assert!(
            cut.iter()
                .all(|piece| piece.len() <= 28 * SAMPLE_RATE && !piece.is_empty())
        );
        assert_eq!(
            cut.iter().map(|piece| piece.len()).sum::<usize>(),
            audio.len()
        );
        // A dictation stays whole.
        assert_eq!(pieces(&noise(20.0, 0.1)).len(), 1);
    }
}
