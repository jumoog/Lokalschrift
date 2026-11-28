//! Puts text into the focused app: set the clipboard, press Ctrl+V, restore the clipboard.

use crate::wide;
use anyhow::{Result, bail};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use windows_sys::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, OpenClipboard,
    RegisterClipboardFormatW, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
    VK_CONTROL, VK_V,
};

const CF_BITMAP: u32 = 2;
const CF_METAFILEPICT: u32 = 3;
const CF_PALETTE: u32 = 9;
const CF_UNICODETEXT: u32 = 13;
const CF_ENHMETAFILE: u32 = 14;
const CF_OWNERDISPLAY: u32 = 0x80;
const CF_DSPFIRST: u32 = 0x81;
const CF_DSPLAST: u32 = 0x8F;
/// How long the target app gets to read the clipboard before it is restored.
const RESTORE_DELAY: Duration = Duration::from_millis(500);

/// Windows clipboard formats that keep text out of clipboard history (Win+V) and cloud sync.
const PRIVATE_FORMATS: [(&str, u32); 3] = [
    ("ExcludeClipboardContentFromMonitorProcessing", 1),
    ("CanIncludeInClipboardHistory", 0),
    ("CanUploadToCloudClipboard", 0),
];

/// Holds the clipboard open, which other apps may briefly block.
struct Open;

impl Open {
    fn new() -> Result<Self> {
        for _ in 0..20 {
            // SAFETY: opening with no owner window is allowed.
            if unsafe { OpenClipboard(std::ptr::null_mut()) } != 0 {
                return Ok(Open);
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        bail!("eine andere App blockiert gerade die Zwischenablage");
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: this value only exists while the clipboard is open.
        unsafe { CloseClipboard() };
    }
}

fn put(format: u32, bytes: &[u8]) -> Result<()> {
    // SAFETY: the memory is sized for `bytes`, and on success the clipboard takes ownership of it.
    unsafe {
        let memory: HGLOBAL = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1));
        if memory.is_null() {
            bail!("nicht genug Speicher für die Zwischenablage");
        }
        let target = GlobalLock(memory).cast::<u8>();
        if target.is_null() {
            GlobalFree(memory);
            bail!("der Speicher der Zwischenablage konnte nicht gesperrt werden");
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), target, bytes.len());
        GlobalUnlock(memory);
        if SetClipboardData(format, memory as HANDLE).is_null() {
            GlobalFree(memory);
            bail!("die Zwischenablage konnte nicht gesetzt werden");
        }
    }
    Ok(())
}

fn set_private_text(text: &str) -> Result<()> {
    let _open = Open::new()?;
    // SAFETY: the clipboard is open.
    unsafe { EmptyClipboard() };
    let bytes: Vec<u8> = wide(text)
        .iter()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    put(CF_UNICODETEXT, &bytes)?;
    for (name, value) in PRIVATE_FORMATS {
        // SAFETY: the name is a valid NUL-terminated string.
        let format = unsafe { RegisterClipboardFormatW(wide(name).as_ptr()) };
        put(format, &value.to_le_bytes())?;
    }
    Ok(())
}

/// Copy a transcript so that clipboard history and cloud sync don't keep it.
pub fn copy_private(text: &str) -> Result<()> {
    set_private_text(text)
}

fn is_global_memory(format: u32) -> bool {
    !matches!(
        format,
        CF_BITMAP | CF_METAFILEPICT | CF_PALETTE | CF_ENHMETAFILE | CF_OWNERDISPLAY
    ) && !(CF_DSPFIRST..=CF_DSPLAST).contains(&format)
}

pub(crate) fn snapshot() -> Result<Vec<(u32, Vec<u8>)>> {
    let _open = Open::new()?;
    let mut saved = Vec::new();
    let mut format = 0;
    // SAFETY: the clipboard is open, and each handle is only read while it's locked.
    unsafe {
        loop {
            format = EnumClipboardFormats(format);
            if format == 0 {
                break;
            }
            if !is_global_memory(format) {
                continue;
            }
            let handle = GetClipboardData(format);
            if handle.is_null() {
                continue;
            }
            let size = GlobalSize(handle as HGLOBAL);
            let source = GlobalLock(handle as HGLOBAL).cast::<u8>();
            if source.is_null() {
                continue;
            }
            if size > 0 {
                saved.push((format, std::slice::from_raw_parts(source, size).to_vec()));
            }
            GlobalUnlock(handle as HGLOBAL);
        }
    }
    Ok(saved)
}

pub(crate) fn read_text() -> Option<String> {
    let _open = Open::new().ok()?;
    // SAFETY: the clipboard is open, and CF_UNICODETEXT data is NUL-terminated UTF-16.
    unsafe {
        let handle = GetClipboardData(CF_UNICODETEXT);
        if handle.is_null() {
            return None;
        }
        let size = GlobalSize(handle as HGLOBAL) / 2;
        let source = GlobalLock(handle as HGLOBAL).cast::<u16>();
        if source.is_null() {
            return None;
        }
        let units = std::slice::from_raw_parts(source, size);
        let end = units.iter().position(|&u| u == 0).unwrap_or(size);
        let text = String::from_utf16_lossy(&units[..end]);
        GlobalUnlock(handle as HGLOBAL);
        Some(text)
    }
}

pub(crate) fn restore(saved: &[(u32, Vec<u8>)]) -> Result<()> {
    let _open = Open::new()?;
    // SAFETY: the clipboard is open.
    unsafe { EmptyClipboard() };
    for (format, bytes) in saved {
        put(*format, bytes)?;
    }
    Ok(())
}

fn key(code: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: code,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

/// What's on the clipboard once a dictation has been pasted.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum AfterPaste {
    /// What was there before.
    #[default]
    Previous,
    /// The dictated text, to paste again. Other programs can read it for as long as it stays there.
    Dictated,
    Nothing,
}

/// What the clipboard held before a paste, waiting to be put back.
struct PendingRestore {
    saved: Vec<(u32, Vec<u8>)>,
    text: String,
    generation: u64,
}

static PENDING: Mutex<Option<PendingRestore>> = Mutex::new(None);
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Put `text` on the clipboard for a moment, then leave it as chosen.
pub(crate) fn lend_clipboard(text: &str, after: AfterPaste) -> Result<()> {
    let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
    if after == AfterPaste::Dictated {
        set_private_text(text)?;
        *pending = None;
        return Ok(());
    }
    // A paste still waiting to restore already holds what the user had. The clipboard itself only
    // holds that paste's text, unless the user copied something since.
    let saved = match pending.as_ref() {
        // Putting back nothing is what empties it.
        _ if after == AfterPaste::Nothing => Ok(Vec::new()),
        Some(earlier) if read_text().as_deref() == Some(earlier.text.as_str()) => {
            Ok(earlier.saved.clone())
        }
        _ => snapshot(),
    };
    set_private_text(text)?;
    // If the clipboard couldn't be read, there's nothing to put back, and emptying it would be worse.
    let Ok(saved) = saved else {
        *pending = None;
        return Ok(());
    };
    let generation = GENERATION.fetch_add(1, Ordering::Relaxed) + 1;
    *pending = Some(PendingRestore {
        saved,
        text: text.to_string(),
        generation,
    });
    drop(pending);
    let _ = std::thread::Builder::new()
        .name("clipboard".into())
        .spawn(move || {
            std::thread::sleep(RESTORE_DELAY);
            let mut pending = PENDING.lock().unwrap_or_else(|e| e.into_inner());
            // A later paste has taken over the job if this one is no longer the latest.
            if pending.as_ref().is_some_and(|p| p.generation == generation)
                && let Some(mine) = pending.take()
                // Leave it alone if the user copied something else in the meantime.
                && read_text().as_deref() == Some(mine.text.as_str())
            {
                let _ = restore(&mine.saved);
            }
        });
    Ok(())
}

/// The window that has the keyboard focus right now.
pub fn focused_window() -> isize {
    // SAFETY: this only reads a window handle.
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow() as isize }
}

/// Paste `text` into the focused window, then put the previous clipboard back.
pub fn paste_text(text: &str, after: AfterPaste) -> Result<()> {
    lend_clipboard(text, after)?;
    let inputs = [
        key(VK_CONTROL, 0),
        key(VK_V, 0),
        key(VK_V, KEYEVENTF_KEYUP),
        key(VK_CONTROL, KEYEVENTF_KEYUP),
    ];
    // SAFETY: the array and its size are correct.
    unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    Ok(())
}

/// Whether the private markers are on the clipboard, for checking this build works.
pub fn private_markers_present() -> bool {
    use windows_sys::Win32::System::DataExchange::IsClipboardFormatAvailable;
    PRIVATE_FORMATS.iter().all(|(name, _)| {
        // SAFETY: the name is a valid NUL-terminated string.
        unsafe { IsClipboardFormatAvailable(RegisterClipboardFormatW(wide(name).as_ptr())) != 0 }
    })
}
