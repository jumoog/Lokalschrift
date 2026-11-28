//! Lokalschrift: hold a key, speak German, and the text lands in whatever app has focus.

pub mod app;
pub mod audio_math;
pub mod autostart;
pub mod backup;
pub mod capture;
pub mod claude;
pub mod detect;
pub mod diarize;
pub mod difflib;
pub mod hotkey;
pub mod import;
pub mod insert;
pub mod instance;
pub mod llm;
pub mod llm_server;
pub mod log;
pub mod measure;
pub mod meetings;
pub mod mel;
pub mod models;
pub mod pipeline;
pub mod playback;
pub mod protect;
pub mod runtime;
pub mod secure;
pub mod selftest;
pub mod settings;
pub mod shell;
pub mod speech;
pub mod store;
pub mod summary;
pub mod tasks;
pub mod teams_mute;
pub mod ui;
pub mod unlock;
pub mod whisper;

#[cfg(test)]
mod device_tests;
#[cfg(test)]
pub(crate) mod test_support;

/// `text` as Windows' wide-character functions take it: UTF-16, ending in a NUL.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// Where Lokalschrift keeps the user's data: %LOCALAPPDATA%\Lokalschrift.
pub fn data_dir() -> anyhow::Result<std::path::PathBuf> {
    Ok(local_app_data()?.join("Lokalschrift"))
}

fn local_app_data() -> anyhow::Result<std::path::PathBuf> {
    use anyhow::Context;
    let base = std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA ist nicht gesetzt")?;
    Ok(std::path::PathBuf::from(base))
}
