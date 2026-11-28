//! Keeping the main window and the floating indicators out of screen sharing and screenshots, by
//! asking Windows to leave them out of what other programs can capture.
//!
//! This is about what ends up in a shared screen by accident. A camera pointed at the screen still
//! sees them, and Windows' own notifications and file dialogs aren't covered.

use anyhow::{Result, bail};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_MONITOR, WDA_NONE,
};

/// Leave a window out of screen captures, or let it be captured again.
pub fn set_protected(window: isize, on: bool) -> Result<()> {
    let window = window as HWND;
    // SAFETY: an unknown handle only makes these calls fail, which is reported.
    unsafe {
        if !on {
            if SetWindowDisplayAffinity(window, WDA_NONE) == 0 {
                bail!("Windows hat das nicht geändert.");
            }
            return Ok(());
        }
        // Older versions of Windows can't leave a window out, but can show it as a black rectangle.
        if SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE) == 0
            && SetWindowDisplayAffinity(window, WDA_MONITOR) == 0
        {
            bail!("Windows konnte dieses Fenster nicht aus Bildschirmaufnahmen heraushalten.");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GetWindowDisplayAffinity, WS_POPUP,
    };

    /// A hidden window of this program, which never appears on screen.
    fn hidden_window(title: &str) -> HWND {
        let class = crate::wide("STATIC");
        let title = crate::wide(title);
        // SAFETY: the strings are NUL-terminated, and STATIC is a class Windows provides.
        let window = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!window.is_null());
        window
    }

    #[test]
    #[ignore = "needs a desktop session that can compose windows"]
    fn windows_records_the_protection() {
        let window = hidden_window(&format!("Lokalschrift capture test {}", std::process::id()));
        let affinity = || {
            let mut value = 0;
            // SAFETY: `window` is valid, and `value` is valid for the call.
            assert_ne!(unsafe { GetWindowDisplayAffinity(window, &mut value) }, 0);
            value
        };
        set_protected(window as isize, true).unwrap();
        assert_eq!(affinity(), WDA_EXCLUDEFROMCAPTURE);
        set_protected(window as isize, false).unwrap();
        assert_eq!(affinity(), WDA_NONE);
        // SAFETY: created above on this thread.
        unsafe { DestroyWindow(window) };
    }
}
