//! Starting with Windows, through the signed-in user's Run key, so it needs no administrator and
//! shows up in Task Manager's list of startup apps, where it can also be turned off.
//!
//! Windows' own settings are the record of whether this is on, so Lokalschrift keeps no copy to fall out of
//! step with them.

use crate::wide;
use anyhow::{Result, bail};
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
    RegSetKeyValueW,
};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Where Task Manager records that a user turned a startup app off.
const APPROVED_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const VALUE: &str = "Lokalschrift";
/// Starting with Windows stays in the tray, with no window.
pub const IN_TRAY: &str = "--in-tray";

/// The command Windows runs, quoted because the path can hold spaces.
fn command_for(exe: &Path) -> String {
    format!("\"{}\" {IN_TRAY}", exe.display())
}

/// The program a stored command runs.
fn program_in(command: &str) -> PathBuf {
    let command = command.trim();
    let command = command.strip_suffix(IN_TRAY).unwrap_or(command);
    PathBuf::from(command.trim().trim_matches('"'))
}

fn read_text(key: &str, value: &str) -> Option<String> {
    let (key, value) = (wide(key), wide(value));
    let mut buffer = vec![0u16; 2048];
    let mut size = (buffer.len() * 2) as u32;
    // SAFETY: the strings are NUL-terminated, and the buffer has the size passed with it.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let end = buffer.iter().position(|&u| u == 0).unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..end]))
}

fn write_text(key: &str, value: &str, text: &str) -> Result<()> {
    let (key, value, text) = (wide(key), wide(value), wide(text));
    // SAFETY: the strings are NUL-terminated, and the size is that of the text's buffer in bytes.
    let status = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            REG_SZ,
            text.as_ptr().cast(),
            (text.len() * 2) as u32,
        )
    };
    if status != ERROR_SUCCESS {
        bail!("Windows konnte das nicht speichern (Fehler {status}).");
    }
    Ok(())
}

/// Remove a value. One that isn't there is already what was wanted.
fn delete(key: &str, value: &str) -> Result<()> {
    let (key, value) = (wide(key), wide(value));
    // SAFETY: the strings are NUL-terminated.
    let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr()) };
    if status != ERROR_SUCCESS && status != ERROR_FILE_NOT_FOUND {
        bail!("Windows konnte das nicht speichern (Fehler {status}).");
    }
    Ok(())
}

/// Whether Task Manager's record says a startup app is off. The first byte of the record is even when
/// it's on, and odd when it's off.
fn turned_off_in_task_manager(record: &[u8]) -> bool {
    record.first().is_some_and(|byte| byte & 1 == 1)
}

fn read_bytes(key: &str, value: &str) -> Vec<u8> {
    let (key, value) = (wide(key), wide(value));
    let mut buffer = vec![0u8; 64];
    let mut size = buffer.len() as u32;
    // SAFETY: the strings are NUL-terminated, and the buffer has the size passed with it.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_BINARY,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != ERROR_SUCCESS {
        return Vec::new();
    }
    buffer.truncate(size as usize);
    buffer
}

/// Whether this program starts with Windows. An entry for another copy doesn't count: what's ticked
/// here should be true of this copy, and ticking it then points the entry here.
fn enabled_in(run_key: &str, approved_key: &str, exe: &Path) -> bool {
    read_text(run_key, VALUE).is_some_and(|command| same_program(&program_in(&command), exe))
        && !turned_off_in_task_manager(&read_bytes(approved_key, VALUE))
}

/// Windows paths don't care about case.
fn same_program(a: &Path, b: &Path) -> bool {
    a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}

/// Whether a program is somewhere only administrators can add files, so that nothing can be planted
/// beside it to be loaded at each sign-in.
fn is_protected(exe: &Path, program_files: Option<&Path>) -> bool {
    let (Some(program_files), Some(folder)) = (program_files, exe.parent()) else {
        return false;
    };
    let mut folder = Some(folder);
    while let Some(current) = folder {
        if same_program(current, program_files) {
            return true;
        }
        folder = current.parent();
    }
    false
}

fn set_in(run_key: &str, approved_key: &str, on: bool, exe: &Path) -> Result<()> {
    if on {
        write_text(run_key, VALUE, &command_for(exe))?;
    } else {
        delete(run_key, VALUE)?;
    }
    // Choosing here overrides an earlier choice in Task Manager, which would otherwise win silently.
    delete(approved_key, VALUE)
}

/// Point an existing entry at this program if it runs one that's gone, as after moving the app, and
/// bring this program's own entry up to date, so signing in doesn't open the window. Leaves an entry
/// for another copy that still exists alone.
fn repair_in(run_key: &str, exe: &Path) -> Result<()> {
    if let Some(command) = read_text(run_key, VALUE) {
        let program = program_in(&command);
        let out_of_date = same_program(&program, exe) && !command.contains(IN_TRAY);
        if !program.is_file() || out_of_date {
            write_text(run_key, VALUE, &command_for(exe))?;
        }
    }
    Ok(())
}

/// Whether Lokalschrift starts when the user signs in to Windows.
pub fn is_enabled() -> bool {
    std::env::current_exe().is_ok_and(|exe| enabled_in(RUN_KEY, APPROVED_KEY, &exe))
}

/// Whether this copy is installed where nobody else can add files to it.
pub fn is_in_protected_folder() -> bool {
    let program_files = std::env::var_os("ProgramFiles").map(PathBuf::from);
    std::env::current_exe().is_ok_and(|exe| is_protected(&exe, program_files.as_deref()))
}

pub fn set_enabled(on: bool) -> Result<()> {
    set_in(RUN_KEY, APPROVED_KEY, on, &std::env::current_exe()?)
}

/// Run at each start. Trouble here is no reason to stop the app.
pub fn repair() {
    if let Ok(exe) = std::env::current_exe()
        && repair_in(RUN_KEY, &exe).is_err()
    {
        crate::log::warn("couldn't update the entry that starts Lokalschrift with Windows");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::temp_dir;
    use std::sync::atomic::{AtomicU32, Ordering};
    use windows_sys::Win32::System::Registry::RegDeleteTreeW;

    /// Keys of their own, so that no test touches the real Run key. Gone when the test ends.
    struct Keys {
        root: String,
        run: String,
        approved: String,
    }

    impl Keys {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let root = format!(
                r"Software\lokalschrift-test-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            Keys {
                run: format!(r"{root}\Run"),
                approved: format!(r"{root}\Approved"),
                root,
            }
        }
    }

    impl Drop for Keys {
        fn drop(&mut self) {
            let root = wide(&self.root);
            // SAFETY: the string is NUL-terminated, and this key is only this test's.
            unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, root.as_ptr()) };
        }
    }

    #[test]
    fn it_turns_on_and_off_and_quotes_the_path() {
        let keys = Keys::new();
        let exe = Path::new(r"C:\Program Files\Lokalschrift\lokalschrift.exe");
        assert!(!enabled_in(&keys.run, &keys.approved, exe));
        set_in(&keys.run, &keys.approved, true, exe).unwrap();
        assert!(enabled_in(&keys.run, &keys.approved, exe));
        assert_eq!(
            read_text(&keys.run, VALUE).as_deref(),
            Some(r#""C:\Program Files\Lokalschrift\lokalschrift.exe" --in-tray"#)
        );
        set_in(&keys.run, &keys.approved, false, exe).unwrap();
        assert!(!enabled_in(&keys.run, &keys.approved, exe));
        // Turning off what's already off is fine.
        set_in(&keys.run, &keys.approved, false, exe).unwrap();
    }

    /// What Task Manager writes when a startup app is turned off there.
    fn write_off_record(approved_key: &str, value: &str) {
        let (approved, value) = (wide(approved_key), wide(value));
        // SAFETY: the strings are NUL-terminated, and the size is that of the data.
        let status = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                approved.as_ptr(),
                value.as_ptr(),
                windows_sys::Win32::System::Registry::REG_BINARY,
                [3u8, 0, 0, 0].as_ptr().cast(),
                4,
            )
        };
        assert_eq!(status, ERROR_SUCCESS);
    }

    #[test]
    fn task_managers_choice_is_seen_and_choosing_here_clears_it() {
        let keys = Keys::new();
        let exe = Path::new(r"C:\Lokalschrift\lokalschrift.exe");
        set_in(&keys.run, &keys.approved, true, exe).unwrap();

        write_off_record(&keys.approved, VALUE);
        assert!(!enabled_in(&keys.run, &keys.approved, exe));

        set_in(&keys.run, &keys.approved, true, exe).unwrap();
        assert!(enabled_in(&keys.run, &keys.approved, exe));
    }

    #[test]
    fn an_entry_for_another_copy_isnt_this_copy_being_on() {
        let keys = Keys::new();
        let installed = Path::new(r"C:\Program Files\Lokalschrift\lokalschrift.exe");
        let elsewhere = Path::new(r"C:\Users\kim\Downloads\lokalschrift.exe");
        set_in(&keys.run, &keys.approved, true, elsewhere).unwrap();
        assert!(!enabled_in(&keys.run, &keys.approved, installed));
        assert!(enabled_in(
            &keys.run,
            &keys.approved,
            Path::new(r"c:\users\KIM\downloads\LOKALSCHRIFT.exe")
        ));
        // Ticking it in this copy takes the entry over.
        set_in(&keys.run, &keys.approved, true, installed).unwrap();
        assert!(enabled_in(&keys.run, &keys.approved, installed));
        assert!(!enabled_in(&keys.run, &keys.approved, elsewhere));
    }

    #[test]
    fn only_program_files_counts_as_protected() {
        let root = Some(Path::new(r"C:\Program Files"));
        assert!(is_protected(
            Path::new(r"C:\Program Files\Lokalschrift\lokalschrift.exe"),
            root
        ));
        assert!(is_protected(
            Path::new(r"c:\program files\LOKALSCHRIFT\lokalschrift.exe"),
            root
        ));
        assert!(!is_protected(
            Path::new(r"C:\Program Files Extra\Lokalschrift\lokalschrift.exe"),
            root
        ));
        assert!(!is_protected(
            Path::new(r"C:\Users\kim\Downloads\lokalschrift.exe"),
            root
        ));
        assert!(!is_protected(
            Path::new(r"C:\Program Files\Lokalschrift\lokalschrift.exe"),
            None
        ));
    }

    #[test]
    fn the_records_first_byte_decides() {
        assert!(!turned_off_in_task_manager(&[]));
        assert!(!turned_off_in_task_manager(&[2, 0, 0]));
        assert!(!turned_off_in_task_manager(&[6, 0, 0]));
        assert!(turned_off_in_task_manager(&[3, 0, 0]));
    }

    #[test]
    fn a_moved_program_is_followed_and_another_copy_is_left_alone() {
        let keys = Keys::new();
        let dir = temp_dir();
        let (here, other) = (dir.join("here.exe"), dir.join("other.exe"));
        std::fs::write(&here, b"").unwrap();

        // Nothing there: nothing gets turned on.
        repair_in(&keys.run, &here).unwrap();
        assert_eq!(read_text(&keys.run, VALUE), None);

        // The old program is gone.
        write_text(&keys.run, VALUE, &command_for(&other)).unwrap();
        repair_in(&keys.run, &here).unwrap();
        assert_eq!(program_in(&read_text(&keys.run, VALUE).unwrap()), here);

        // This program's own entry from before it stayed in the tray by asking.
        write_text(&keys.run, VALUE, &format!("\"{}\"", here.display())).unwrap();
        repair_in(&keys.run, &here).unwrap();
        assert_eq!(
            read_text(&keys.run, VALUE).unwrap(),
            format!("\"{}\" {IN_TRAY}", here.display())
        );

        // Another copy still exists.
        std::fs::write(&other, b"").unwrap();
        write_text(&keys.run, VALUE, &command_for(&other)).unwrap();
        repair_in(&keys.run, &here).unwrap();
        assert_eq!(program_in(&read_text(&keys.run, VALUE).unwrap()), other);
    }
}
