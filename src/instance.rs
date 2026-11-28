//! Starting Lokalschrift again while it runs asks the running one to open its window, since a program that
//! silently does nothing looks broken. Opening still asks who's there, so this gives nobody a way in.

use crate::wide;
use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{
    CreateEventW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent, WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};

/// Only within this sign-in session.
pub const OPEN_REQUESTS: &str = "Local\\lokalschrift-open-window";

/// Ask the running Lokalschrift to open its window. False if it doesn't listen for that, as an older version
/// doesn't, so that whoever started this can be told.
pub fn ask_running_to_open(name: &str) -> bool {
    // SAFETY: the name is valid and NUL-terminated, and the handle is closed here.
    unsafe {
        let event = OpenEventW(EVENT_MODIFY_STATE, 0, wide(name).as_ptr());
        if event.is_null() {
            return false;
        }
        // Whoever started this is at the keyboard, which lets the other program come to the front.
        AllowSetForegroundWindow(ASFW_ANY);
        let asked = SetEvent(event) != 0;
        CloseHandle(event);
        asked
    }
}

/// Where requests to open the window arrive. Exists from early on, so that a request made while Lokalschrift
/// is still starting waits instead of being lost.
pub struct OpenRequests {
    event: isize,
}

impl OpenRequests {
    pub fn create(name: &str) -> Option<Self> {
        // SAFETY: the name is valid and NUL-terminated. The handle stays open for the program's life.
        let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, wide(name).as_ptr()) };
        (!event.is_null()).then_some(OpenRequests {
            event: event as isize,
        })
    }

    /// Call this for each request, for as long as the program runs.
    pub fn forward(self, mut on_request: impl FnMut() + Send + 'static) {
        std::thread::spawn(move || {
            // SAFETY: the handle stays open, as nothing closes it.
            while unsafe { WaitForSingleObject(self.event as _, INFINITE) } == WAIT_OBJECT_0 {
                on_request();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn a_request_reaches_whoever_listens_even_if_made_before_they_do() {
        let name = format!("Local\\lokalschrift-test-open-{}", std::process::id());
        assert!(
            !ask_running_to_open(&name),
            "nobody listens yet, so asking has to say so"
        );

        let requests = OpenRequests::create(&name).unwrap();
        assert!(ask_running_to_open(&name));
        let (arrived, arrivals) = mpsc::channel();
        requests.forward(move || arrived.send(()).unwrap());
        arrivals.recv_timeout(Duration::from_secs(5)).unwrap();

        assert!(ask_running_to_open(&name));
        arrivals.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(arrivals.recv_timeout(Duration::from_millis(100)).is_err());
    }
}
