//! Finding the native libraries, which ship next to the exe.

use anyhow::{Context, Result};
use libloading::Library;
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use windows_sys::Win32::System::LibraryLoader::{
    GetModuleFileNameW, GetModuleHandleW, SetDllDirectoryW,
};

/// The folder holding the native libraries: the `runtime` folder beside the exe, or `LOKALSCHRIFT_RUNTIME`.
pub fn runtime_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("LOKALSCHRIFT_RUNTIME") {
        return Ok(PathBuf::from(dir));
    }
    let exe = std::env::current_exe().context("die Programmdatei wurde nicht gefunden")?;
    Ok(exe
        .parent()
        .context("die Programmdatei liegt in keinem Ordner")?
        .join("runtime"))
}

/// Make the native libraries loadable. Their dependencies are found through the same folder.
pub fn prepare(dir: &Path) -> Result<()> {
    static DONE: OnceLock<()> = OnceLock::new();
    if DONE.get().is_some() {
        return Ok(());
    }
    anyhow::ensure!(
        dir.join("openvino_c.dll").exists(),
        "openvino_c.dll liegt nicht in {}",
        dir.display()
    );
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut entries = vec![dir.to_path_buf()];
    entries.extend(std::env::split_paths(&path));
    let joined = std::env::join_paths(entries).context("der Pfad zur Laufzeit ist ungültig")?;
    // SAFETY: called once at startup, before any other thread reads the environment.
    unsafe { std::env::set_var("PATH", joined) };
    // Search this folder ahead of System32, which can hold older copies of the same libraries such
    // as onnxruntime.dll. This also takes the current folder out of the search order.
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: `wide` is a valid NUL-terminated path.
    anyhow::ensure!(
        unsafe { SetDllDirectoryW(wide.as_ptr()) } != 0,
        "der Bibliotheksordner konnte nicht gesetzt werden"
    );
    claim(dir, "onnxruntime.dll");
    let _ = DONE.set(());
    Ok(())
}

/// Load the library `name` from `dir`, finding its dependencies in `dir` first. `prepare` alone
/// isn't enough: shell extensions in a file dialog can reset the folder it sets, and System32 then
/// comes before PATH, with Windows' own, older onnxruntime.dll in it.
pub fn load(dir: &Path, name: &str) -> Result<Library, libloading::Error> {
    use libloading::os::windows::{
        LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
        Library as WindowsLibrary,
    };
    // The flag that finds dependencies beside the library only takes an absolute path, and
    // LOKALSCHRIFT_RUNTIME can be relative.
    let path = std::path::absolute(dir.join(name)).unwrap_or_else(|_| dir.join(name));
    // SAFETY: these are the libraries shipped with Lokalschrift, loaded by full path.
    unsafe {
        WindowsLibrary::load_with_flags(
            path,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
        )
    }
    .map(Into::into)
}

/// Load our copy of `name` now and keep it for the life of the process. Windows binds a later import
/// of a library by name to whichever copy with that name is already loaded. Windows 11 has its own,
/// older onnxruntime.dll in System32, and once something in the process has loaded that one first,
/// for example a shell extension or an audio component, sherpa-onnx gets it too and speaker
/// separation fails until the next start. A missing or broken copy is left to the feature that needs
/// it to report, so that dictation still starts.
fn claim(dir: &Path, name: &str) {
    if !dir.join(name).exists() {
        return;
    }
    if !is_ours(dir, name) {
        crate::log::warn(&format!("another {name} was already loaded at startup"));
        return;
    }
    match load(dir, name) {
        Ok(library) => std::mem::forget(library),
        Err(_) => crate::log::warn(&format!("couldn't load {name} at startup")),
    }
}

/// The file the loaded library called `name` came from, if one is loaded.
pub fn loaded_from(name: &str) -> Option<PathBuf> {
    let wide = crate::wide(name);
    // SAFETY: `wide` is NUL-terminated, and the handle isn't kept.
    let module = unsafe { GetModuleHandleW(wide.as_ptr()) };
    if module.is_null() {
        return None;
    }
    let mut buffer = vec![0u16; 32_768];
    // SAFETY: the buffer is as long as the size given.
    let length = unsafe { GetModuleFileNameW(module, buffer.as_mut_ptr(), buffer.len() as u32) };
    (length > 0).then(|| PathBuf::from(OsString::from_wide(&buffer[..length as usize])))
}

/// Whether the loaded library called `name`, if any, is the one in `dir`.
pub fn is_ours(dir: &Path, name: &str) -> bool {
    let Some(loaded) = loaded_from(name) else {
        return true;
    };
    let same = |a: &Path, b: &Path| {
        let a = a.canonicalize().unwrap_or_else(|_| a.to_path_buf());
        let b = b.canonicalize().unwrap_or_else(|_| b.to_path_buf());
        a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
    };
    same(&loaded, &dir.join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_loaded_library_is_found_where_it_came_from() {
        let kernel = loaded_from("kernel32.dll").unwrap();
        assert!(
            kernel
                .to_string_lossy()
                .to_lowercase()
                .ends_with(r"system32\kernel32.dll"),
            "{}",
            kernel.display()
        );
        assert!(loaded_from("no-such-library-here.dll").is_none());
    }

    #[test]
    fn only_the_copy_in_the_folder_counts_as_ours() {
        let system = loaded_from("kernel32.dll").unwrap();
        assert!(is_ours(system.parent().unwrap(), "KERNEL32.DLL"));
        assert!(!is_ours(Path::new(r"C:\elsewhere"), "kernel32.dll"));
        assert!(is_ours(
            Path::new(r"C:\elsewhere"),
            "no-such-library-here.dll"
        ));
    }

    #[test]
    fn a_broken_copy_is_not_claimed_and_doesnt_stop_startup() {
        let dir = crate::test_support::temp_dir();
        std::fs::write(dir.join("broken-library-here.dll"), b"not a library").unwrap();
        claim(&dir, "broken-library-here.dll");
        assert!(loaded_from("broken-library-here.dll").is_none());
    }
}
