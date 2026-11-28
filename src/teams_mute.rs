//! Whether you're muted in Teams, so that a meeting recording can leave your microphone out too.
//!
//! Lokalschrift records the microphone itself, so Teams' mute doesn't reach it. Teams doesn't tell
//! other programs either: its interface for third-party devices was retired on 30 June 2026, and its
//! mute button changes nothing Windows' audio system shows, as Teams keeps the microphone open and
//! drops the sound itself. What does show is that button in the meeting window. Its accessible name
//! says what a click would do, "Mute mic" while you can be heard and "Unmute mic" while you're muted,
//! and this reads it through UI Automation, the interface screen readers use. It also reads whether
//! Teams is muted in the Windows volume mixer, which the button doesn't show. Nothing is sent anywhere,
//! and nothing in Teams is changed.
//!
//! It depends on Teams' wording, so a new version of Teams can break it. When the button can't be
//! found, the answer is "don't know", which never mutes: a misreading must not drop your voice from a
//! recording without anyone noticing.

use crate::detect::{self, AudioSessions, TeamsProcesses};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationCondition, IUIAutomationElement, TreeScope_Children,
    TreeScope_Descendants, UIA_ButtonControlTypeId, UIA_ControlTypePropertyId,
};

const CHECK_EVERY: Duration = Duration::from_millis(750);
/// Looking through Teams' windows for the button is slow, so without one it's only done this often.
const SEARCH_EVERY: Duration = Duration::from_secs(3);

/// What a button's accessible name says about the microphone: `Some(true)` if you're muted, as the
/// button would unmute you, `Some(false)` if you can be heard, and `None` for any other button.
pub fn classify(name: &str) -> Option<bool> {
    let lower = name.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    // Only your own microphone's button: one that names the microphone ("mic", or "Mikrofon" in
    // German), or says nothing but mute and its shortcut. Buttons in the list of people mute
    // someone else, such as "Mute Alex" or "Mute all", and say nothing about you.
    const BARE: [&str; 9] = [
        "mute",
        "unmute",
        "stummschalten",
        "stummschaltung",
        "aufheben",
        "ctrl",
        "strg",
        "shift",
        "umschalt",
    ];
    let bare = words.iter().all(|w| BARE.contains(w) || *w == "m");
    if !(names_microphone(&lower) || bare) || words.iter().any(|w| *w == "all" || *w == "alle") {
        return None;
    }
    // "Unmute" contains "mute", so what a muted button says comes first.
    if lower.contains("unmute") || words.contains(&"aufheben") || words.contains(&"einschalten") {
        Some(true)
    } else if lower.contains("mute")
        || lower.contains("stummschalten")
        || words.contains(&"ausschalten")
    {
        Some(false)
    } else {
        None
    }
}

/// Teams' button and the volume mixer, put together. Either one muting means muted. A reading of
/// "heard" from one is enough to say so, and with neither there is no answer.
pub fn combine(button: Option<bool>, mixer: Option<bool>) -> Option<bool> {
    match (button, mixer) {
        (Some(true), _) | (_, Some(true)) => Some(true),
        (Some(false), _) | (_, Some(false)) => Some(false),
        (None, None) => None,
    }
}

/// Whether a button names the microphone, as the meeting's own mute button does, rather than only
/// saying "Mute", which a muted chat or channel elsewhere in Teams can say too.
fn names_microphone(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.contains("mic") || lower.contains("mikro")
}

/// Finds and reads Teams' mute button. Keeps the button it found, since that usually stays while only
/// its name changes.
struct Button {
    automation: IUIAutomation,
    everything: IUIAutomationCondition,
    buttons: IUIAutomationCondition,
    found: Option<IUIAutomationElement>,
    /// The button found only says "Mute", so a better one is still looked for.
    found_is_bare: bool,
    searched_at: Option<Instant>,
}

impl Button {
    /// Needs a thread set up for COM.
    fn new() -> windows::core::Result<Self> {
        // SAFETY: creating a system object with no outer object, and conditions from it.
        unsafe {
            let automation: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_ALL)?;
            let everything = automation.CreateTrueCondition()?;
            let buttons = automation.CreatePropertyCondition(
                UIA_ControlTypePropertyId,
                &VARIANT::from(UIA_ButtonControlTypeId.0),
            )?;
            Ok(Button {
                automation,
                everything,
                buttons,
                found: None,
                found_is_bare: false,
                searched_at: None,
            })
        }
    }

    fn forget(&mut self) {
        self.found = None;
        self.searched_at = None;
    }

    fn read(&mut self) -> Option<bool> {
        let had_one = self.found.is_some();
        // SAFETY: reading a property of an element this thread holds.
        let known = self
            .found
            .as_ref()
            .and_then(|button| unsafe { button.CurrentName() }.ok())
            .and_then(|name| classify(&name.to_string()));
        let due = self
            .searched_at
            .is_none_or(|at| at.elapsed() >= SEARCH_EVERY);
        if known.is_some() && !(self.found_is_bare && due) {
            return known;
        }
        // Teams can replace the button when it's pressed, so a button that stopped answering is
        // looked for again at once: waiting would read as "not muted" just after muting.
        if known.is_none() && !had_one && !due {
            return None;
        }
        if known.is_none() {
            self.found = None;
        }
        self.searched_at = Some(Instant::now());
        self.search().or(known)
    }

    /// Look through Teams' windows. Only its meeting window has the button. One that names the
    /// microphone wins over one that only says "Mute".
    fn search(&mut self) -> Option<bool> {
        let mut bare: Option<(IUIAutomationElement, bool)> = None;
        let mut running = None;
        // SAFETY: UI Automation calls on objects this thread holds. Elements can disappear at any
        // moment, which only makes a call fail.
        unsafe {
            let root = self.automation.GetRootElement().ok()?;
            let windows = root.FindAll(TreeScope_Children, &self.everything).ok()?;
            for index in 0..windows.Length().unwrap_or(0) {
                let Ok(window) = windows.GetElement(index) else {
                    continue;
                };
                let pid = window.CurrentProcessId().unwrap_or(0) as u32;
                let running = running.get_or_insert_with(detect::processes);
                if pid == 0 || !detect::belongs_to_teams(pid, running) {
                    continue;
                }
                let Ok(buttons) = window.FindAll(TreeScope_Descendants, &self.buttons) else {
                    continue;
                };
                for item in 0..buttons.Length().unwrap_or(0) {
                    let Ok(button) = buttons.GetElement(item) else {
                        continue;
                    };
                    let Ok(name) = button.CurrentName() else {
                        continue;
                    };
                    let name = name.to_string();
                    let Some(muted) = classify(&name) else {
                        continue;
                    };
                    if names_microphone(&name) {
                        self.found = Some(button);
                        self.found_is_bare = false;
                        return Some(muted);
                    }
                    bare.get_or_insert((button, muted));
                }
            }
        }
        let (button, muted) = bare?;
        self.found = Some(button);
        self.found_is_bare = true;
        Some(muted)
    }
}

/// Whether Teams is muted in the volume mixer, from its microphone sessions.
fn mixer(sessions: &AudioSessions, teams: &mut TeamsProcesses) -> Option<bool> {
    let uses = sessions.capture_uses().ok()?;
    teams.update(&uses, detect::processes);
    let mut heard = None;
    for used in uses.iter().filter(|u| teams.is_teams(u)) {
        if used.muted {
            return Some(true);
        }
        heard = Some(false);
    }
    heard
}

/// How often the watcher looks whether it should start or stop, so a recording learns quickly.
const NOTICE_EVERY: Duration = Duration::from_millis(50);

/// Watch Teams' mute on a thread of its own, for the life of the program. It looks while the
/// returned number isn't 0, and that number tells recordings apart: `on_change` gets it with each
/// reading, the first one as soon as a new number is set, so a reading meant for one recording can't
/// reach the next.
pub fn start(on_change: impl FnMut(u64, Option<bool>) + Send + 'static) -> Arc<AtomicU64> {
    let watching = Arc::new(AtomicU64::new(0));
    let flag = Arc::clone(&watching);
    let mut on_change = on_change;
    let _ = std::thread::Builder::new()
        .name("teams-mute".into())
        .spawn(move || {
            // Sets this thread up for COM, which UI Automation needs too.
            let sessions = match AudioSessions::new() {
                Ok(sessions) => sessions,
                Err(error) => {
                    crate::log::warn(&format!("can't check Teams' mute: {error}"));
                    return;
                }
            };
            let mut button = match Button::new() {
                Ok(button) => Some(button),
                Err(error) => {
                    crate::log::warn(&format!("can't read Teams' mute button: {error}"));
                    None
                }
            };
            let mut teams = TeamsProcesses::default();
            let mut watched = 0;
            // What was last said for `watched`, or nothing yet.
            let mut last: Option<Option<bool>> = None;
            loop {
                let number = flag.load(Ordering::Relaxed);
                if number != watched {
                    watched = number;
                    last = None;
                    if let Some(button) = button.as_mut() {
                        button.forget();
                    }
                }
                if watched != 0 {
                    let from_button = button.as_mut().and_then(Button::read);
                    let now = combine(from_button, mixer(&sessions, &mut teams));
                    if last != Some(now) {
                        crate::log::info(match now {
                            Some(true) => "Teams reads as muted",
                            Some(false) => "Teams reads as not muted",
                            None => "Teams' mute can't be read",
                        });
                        last = Some(now);
                        on_change(watched, now);
                    }
                }
                let mut waited = Duration::ZERO;
                while waited < CHECK_EVERY && flag.load(Ordering::Relaxed) == watched {
                    std::thread::sleep(NOTICE_EVERY);
                    waited += NOTICE_EVERY;
                }
            }
        });
    watching
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_teams_uses_say_whether_you_are_muted() {
        // As Teams 26183 names its button in English, from TEAMS2HA's observations.
        assert_eq!(classify("Mute mic"), Some(false));
        assert_eq!(classify("Unmute mic"), Some(true));
        assert_eq!(classify("Unmute mic (Ctrl+Shift+M)"), Some(true));
        // Likely German wordings.
        assert_eq!(classify("Mikrofon stummschalten"), Some(false));
        assert_eq!(
            classify("Stummschaltung des Mikrofons aufheben"),
            Some(true)
        );
        assert_eq!(classify("Mikrofon ausschalten"), Some(false));
        assert_eq!(classify("Mikrofon einschalten"), Some(true));
        assert_eq!(classify("Stummschalten (Strg+Umschalt+M)"), Some(false));
        assert_eq!(
            classify("Stummschaltung aufheben (Strg+Umschalt+M)"),
            Some(true)
        );
        assert_eq!(classify("Unmute"), Some(true));
    }

    #[test]
    fn other_buttons_say_nothing() {
        assert_eq!(classify("Leave"), None);
        assert_eq!(classify("Verlassen"), None);
        assert_eq!(classify("Mute Alex"), None);
        assert_eq!(classify("Alex stummschalten"), None);
        assert_eq!(classify("Mute all mics"), None);
        assert_eq!(classify("Alle Mikrofone stummschalten"), None);
        assert_eq!(classify("Mikrofoneinstellungen"), None);
        assert_eq!(classify(""), None);
    }

    #[test]
    fn either_source_muting_means_muted_and_nothing_means_no_answer() {
        assert_eq!(combine(Some(true), Some(false)), Some(true));
        assert_eq!(combine(Some(false), Some(true)), Some(true));
        assert_eq!(combine(Some(false), None), Some(false));
        assert_eq!(combine(None, Some(false)), Some(false));
        assert_eq!(combine(None, None), None);
    }
}
