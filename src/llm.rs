//! The language model, through OpenVINO GenAI's C API. It takes several GB of memory, so hold it
//! only while it's needed.

use crate::summary::{
    self, Generated, MAX_PROMPT_TOKENS, MAX_RESPONSE_TOKENS, OVERVIEW_RESPONSE_TOKENS,
    POLISH_RESPONSE_TOKENS, SECTION_RESPONSE_TOKENS,
};
use anyhow::{Context, Result, ensure};
use libloading::{Library, Symbol};
use std::collections::HashMap;
use std::ffi::{CString, c_char, c_void};
use std::path::Path;

const REPETITION_PENALTY: f32 = 1.1;

pub fn load_library(runtime: &Path) -> Result<Library> {
    crate::runtime::load(runtime, "openvino_genai_c.dll")
        .context("die Laufzeit des Sprachmodells konnte nicht geladen werden")
}

fn check(status: i32, action: &str) -> Result<()> {
    ensure!(
        status == 0,
        "{action} ist fehlgeschlagen (OpenVINO-Status {status})"
    );
    Ok(())
}

#[repr(C)]
struct Streamer {
    callback: unsafe extern "C" fn(*const c_char, *mut c_void) -> i32,
    argument: *mut c_void,
}

unsafe extern "C" fn count_token(_piece: *const c_char, argument: *mut c_void) -> i32 {
    // SAFETY: `argument` points to the counter in `generate`, which outlives the call.
    unsafe { *argument.cast::<usize>() += 1 };
    0 // keep going
}

pub struct Summarizer {
    library: Library,
    pipeline: *mut c_void,
    configs: HashMap<usize, *mut c_void>,
    pub device: String,
}

impl Summarizer {
    pub fn new(runtime: &Path, model: &Path, cache: &Path, device: &str) -> Result<Self> {
        std::fs::create_dir_all(cache)?;
        let library = load_library(runtime)?;
        let model_text = CString::new(model.to_string_lossy().as_bytes())?;
        let device_text = CString::new(device)?;
        let cache_text = CString::new(cache.to_string_lossy().as_bytes())?;
        let mut pipeline: *mut c_void = std::ptr::null_mut();
        // SAFETY: the signature matches llm_pipeline.h, and the strings outlive the call.
        let status = unsafe {
            let create: Symbol<
                unsafe extern "C" fn(
                    *const c_char,
                    *const c_char,
                    usize,
                    *mut *mut c_void,
                    ...
                ) -> i32,
            > = library.get(b"ov_genai_llm_pipeline_create\0")?;
            if device == "NPU" {
                let prompt = CString::new(MAX_PROMPT_TOKENS.to_string())?;
                let response = CString::new(MAX_RESPONSE_TOKENS.to_string())?;
                create(
                    model_text.as_ptr(),
                    device_text.as_ptr(),
                    6,
                    &mut pipeline,
                    c"MAX_PROMPT_LEN".as_ptr(),
                    prompt.as_ptr(),
                    c"MIN_RESPONSE_LEN".as_ptr(),
                    response.as_ptr(),
                    c"CACHE_DIR".as_ptr(),
                    cache_text.as_ptr(),
                )
            } else {
                create(
                    model_text.as_ptr(),
                    device_text.as_ptr(),
                    2,
                    &mut pipeline,
                    c"CACHE_DIR".as_ptr(),
                    cache_text.as_ptr(),
                )
            }
        };
        check(status, "das Laden des Sprachmodells")?;
        let mut summarizer = Summarizer {
            library,
            pipeline,
            configs: HashMap::new(),
            device: device.to_string(),
        };
        for tokens in [
            SECTION_RESPONSE_TOKENS,
            OVERVIEW_RESPONSE_TOKENS,
            POLISH_RESPONSE_TOKENS,
        ] {
            summarizer.add_config(cache, tokens)?;
        }
        Ok(summarizer)
    }

    /// The C API has no setter for the repetition penalty, so settings come from a JSON file.
    fn add_config(&mut self, cache: &Path, tokens: usize) -> Result<()> {
        let path = cache.join(format!("generation_{tokens}.json"));
        let json = serde_json::json!({
            "max_new_tokens": tokens,
            "do_sample": false,
            "repetition_penalty": REPETITION_PENALTY,
        });
        std::fs::write(&path, json.to_string())?;
        let text = CString::new(path.to_string_lossy().as_bytes())?;
        let mut config: *mut c_void = std::ptr::null_mut();
        // SAFETY: the signature matches generation_config.h.
        let status = unsafe {
            let create: Symbol<unsafe extern "C" fn(*const c_char, *mut *mut c_void) -> i32> = self
                .library
                .get(b"ov_genai_generation_config_create_from_json\0")?;
            create(text.as_ptr(), &mut config)
        };
        check(status, "das Einrichten des Sprachmodells")?;
        self.configs.insert(tokens, config);
        Ok(())
    }

    pub fn generate(&mut self, prompt: &str, max_tokens: usize) -> Result<Generated> {
        let config = *self
            .configs
            .get(&max_tokens)
            .context("keine Einstellungen für diese Antwortlänge")?;
        let input = CString::new(format!("{prompt} /no_think"))?;
        let mut results: *mut c_void = std::ptr::null_mut();
        // The API doesn't report how long an answer was, so count the pieces as they stream out.
        let mut tokens = 0usize;
        let streamer = Streamer {
            callback: count_token,
            argument: (&mut tokens as *mut usize).cast(),
        };
        // SAFETY: the signatures match llm_pipeline.h, and every pointer is valid for the calls.
        unsafe {
            let generate: Symbol<
                unsafe extern "C" fn(
                    *mut c_void,
                    *const c_char,
                    *const c_void,
                    *const Streamer,
                    *mut *mut c_void,
                ) -> i32,
            > = self.library.get(b"ov_genai_llm_pipeline_generate\0")?;
            check(
                generate(
                    self.pipeline,
                    input.as_ptr(),
                    config,
                    &streamer,
                    &mut results,
                ),
                "das Sprachmodell",
            )?;
            let get_string: Symbol<
                unsafe extern "C" fn(*const c_void, *mut c_char, *mut usize) -> i32,
            > = self.library.get(b"ov_genai_decoded_results_get_string\0")?;
            let free: Symbol<unsafe extern "C" fn(*mut c_void)> =
                self.library.get(b"ov_genai_decoded_results_free\0")?;
            let mut size = 0usize;
            let sized = get_string(results, std::ptr::null_mut(), &mut size);
            let mut buffer = vec![0u8; size];
            let filled = get_string(results, buffer.as_mut_ptr().cast(), &mut size);
            free(results);
            check(sized, "das Lesen der Modellantwort")?;
            check(filled, "das Lesen der Modellantwort")?;
            let end = buffer.iter().position(|&b| b == 0).unwrap_or(buffer.len());
            Ok(Generated {
                text: String::from_utf8_lossy(&buffer[..end]).into_owned(),
                tokens,
            })
        }
    }

    /// Rewrite a dictation so that it reads well, or nothing if the result can't be trusted.
    pub fn polish(&mut self, text: &str) -> Result<Option<String>> {
        let generated = self.generate(&summary::polish_prompt(text), POLISH_RESPONSE_TOKENS)?;
        Ok(summary::accept_polish(text, &generated))
    }

    pub fn summarize(
        &mut self,
        lines: &[String],
        on_progress: &mut dyn FnMut(&str),
    ) -> Result<String> {
        let mut generate = |prompt: &str, max: usize| self.generate(prompt, max);
        summary::summarize_lines(
            lines,
            &mut generate,
            &summary::estimate_tokens,
            on_progress,
            MAX_PROMPT_TOKENS,
        )
    }
}

impl Drop for Summarizer {
    fn drop(&mut self) {
        // SAFETY: these handles came from the matching create calls and aren't used after this.
        unsafe {
            if let Ok(free) = self
                .library
                .get::<unsafe extern "C" fn(*mut c_void)>(b"ov_genai_generation_config_free\0")
            {
                for config in self.configs.values() {
                    free(*config);
                }
            }
            if let Ok(free) = self
                .library
                .get::<unsafe extern "C" fn(*mut c_void)>(b"ov_genai_llm_pipeline_free\0")
            {
                free(self.pipeline);
            }
        }
    }
}
