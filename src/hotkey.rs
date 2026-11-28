//! Global hold-to-talk key, through a low-level keyboard hook. The hook only compares each key with
//! the hotkey and keeps nothing. It also hears Right Ctrl answering the question whether to record a
//! meeting, while that question is on screen.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_ESCAPE, VK_F8, VK_F9, VK_F10, VK_LCONTROL, VK_LWIN, VK_MENU, VK_PAUSE,
    VK_RCONTROL, VK_RWIN, VK_SCROLL, VK_SHIFT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG,
    SetWindowsHookExW, TranslateMessage, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN,
    WM_SYSKEYUP,
};

/// Keys offered in Settings. These don't type anything, or are rarely used alone.
pub const HOTKEYS: [(&str, u16); 6] = [
    ("Right Ctrl", VK_RCONTROL),
    ("F8", VK_F8),
    ("F9", VK_F9),
    ("F10", VK_F10),
    ("Pause", VK_PAUSE),
    ("Scroll Lock", VK_SCROLL),
];
pub const DEFAULT_HOTKEY: &str = "Right Ctrl";

/// How a key's name reads on a German keyboard. The names above are what's stored in the settings.
pub fn hotkey_label(name: &str) -> &str {
    match name {
        "Right Ctrl" => "Strg rechts",
        "Scroll Lock" => "Rollen",
        other => other,
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum HotkeyEvent {
    Pressed,
    Released,
    Cancelled,
    /// Right Ctrl, pressed alone while the question whether to record a meeting was on screen.
    Confirmed,
}

/// How the key is used.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum TalkMode {
    /// Talk while it's held down.
    #[default]
    Hold,
    /// One press starts, the next one stops, so long dictations don't tie up a finger.
    Toggle,
}

/// What kind of key something is, as far as dictation cares.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Key {
    Hotkey,
    Escape,
    Other,
}

/// Tracks the key and whether a recording is running.
///
/// When holding, pressing any other key cancels, so normal shortcuts such as Right Ctrl+C don't produce
/// a dictation. When toggling, the key counts on its way back up, and only if nothing else was pressed
/// with it, for the same reason. Typing goes on while recording, so only Escape cancels.
#[derive(Default)]
pub struct HoldState {
    mode: TalkMode,
    held: bool,
    /// Holding: another key was pressed. Toggling: this press was part of a shortcut.
    interrupted: bool,
    recording: bool,
}

impl HoldState {
    pub fn new(mode: TalkMode) -> Self {
        HoldState {
            mode,
            ..HoldState::default()
        }
    }

    pub fn key_down(&mut self, key: Key) -> Option<HotkeyEvent> {
        if key == Key::Hotkey {
            // Otherwise this is auto-repeat.
            if !self.held {
                self.held = true;
                self.interrupted = false;
                if self.mode == TalkMode::Hold {
                    self.recording = true;
                    return Some(HotkeyEvent::Pressed);
                }
            }
            return None;
        }
        self.interrupted = self.held;
        let cancels = self.recording && (self.mode == TalkMode::Hold || key == Key::Escape);
        if cancels {
            self.recording = false;
            return Some(HotkeyEvent::Cancelled);
        }
        None
    }

    pub fn key_up(&mut self, key: Key) -> Option<HotkeyEvent> {
        if key != Key::Hotkey || !self.held {
            return None;
        }
        self.held = false;
        match self.mode {
            TalkMode::Hold if self.recording => {
                self.recording = false;
                Some(HotkeyEvent::Released)
            }
            TalkMode::Hold => None,
            TalkMode::Toggle if self.interrupted => None,
            TalkMode::Toggle if self.recording => {
                self.recording = false;
                Some(HotkeyEvent::Released)
            }
            TalkMode::Toggle => {
                self.recording = true;
                Some(HotkeyEvent::Pressed)
            }
        }
    }

    /// The recording ended some other way, so the next press starts a new one.
    pub fn recording_ended(&mut self) {
        self.recording = false;
    }
}

/// Where a press of Right Ctrl goes, as far as the question whether to record a meeting cares.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ConfirmUp {
    /// The press isn't the question's, so dictation handles it as usual.
    ForDictation,
    /// The press was the question's but doesn't answer it: it was part of a shortcut, or the question
    /// went away meanwhile.
    Ignored,
    Confirmed,
}

/// Right Ctrl answering the question whether to record a meeting.
///
/// Only a press that starts while the question is up counts, so a key already held when it appears,
/// for a dictation say, can't answer a question nobody has read yet. A press together with another
/// key, such as Right Ctrl+C or Shift+Right Ctrl, isn't an answer either, whichever went down first. A press that counts belongs to the question
/// alone and starts no dictation, even when Right Ctrl is the dictation key.
#[derive(Default)]
pub struct ConfirmKey {
    asking: bool,
    held: bool,
    /// This press began while the question was up.
    counts: bool,
    /// Another key went down during this press.
    combined: bool,
}

impl ConfirmKey {
    pub fn set_asking(&mut self, asking: bool) {
        self.asking = asking;
    }

    /// Right Ctrl went down, with `others_held` saying whether another key was already down. Whether
    /// dictation should see it.
    pub fn key_down(&mut self, others_held: bool) -> bool {
        // Otherwise this is auto-repeat, which belongs to the press it repeats.
        if !self.held {
            self.held = true;
            self.combined = others_held;
            self.counts = self.asking;
        }
        !self.counts
    }

    pub fn other_key_down(&mut self) {
        if self.held {
            self.combined = true;
        }
    }

    pub fn key_up(&mut self) -> ConfirmUp {
        let was_held = std::mem::take(&mut self.held);
        if !was_held || !std::mem::take(&mut self.counts) {
            return ConfirmUp::ForDictation;
        }
        if self.combined || !self.asking {
            return ConfirmUp::Ignored;
        }
        // One answer is enough, and the shell takes the question down.
        self.asking = false;
        ConfirmUp::Confirmed
    }
}

/// What other threads ask of the hook. They never touch the hook's own state: a low-level hook that
/// had to wait for a lock would hold up every key press on the machine, and one that skipped a key
/// instead could miss a key coming back up and get stuck thinking it's held. So requests go through
/// these, and the hook takes them up at its next key, before deciding anything about it.
struct Requests {
    key: AtomicU16,
    /// 0 for holding, 1 for toggling.
    mode: AtomicU8,
    /// Counts changes of key or mode, each of which starts the key's state afresh.
    reset: AtomicU32,
    /// Counts recordings that ended without the key.
    ended: AtomicU32,
    asking: AtomicBool,
}

impl Requests {
    const fn new() -> Self {
        Requests {
            key: AtomicU16::new(VK_RCONTROL),
            mode: AtomicU8::new(0),
            reset: AtomicU32::new(0),
            ended: AtomicU32::new(0),
            asking: AtomicBool::new(false),
        }
    }

    /// Ask for a key and mode, which start the key's state afresh.
    fn reset(&self, key: u16, mode: TalkMode) {
        self.key.store(key, Ordering::Relaxed);
        self.mode.store(mode_number(mode), Ordering::Relaxed);
        self.reset.fetch_add(1, Ordering::Release);
    }

    fn mode(&self) -> TalkMode {
        if self.mode.load(Ordering::Relaxed) == 1 {
            TalkMode::Toggle
        } else {
            TalkMode::Hold
        }
    }
}

static REQUESTS: Requests = Requests::new();

fn mode_number(mode: TalkMode) -> u8 {
    match mode {
        TalkMode::Hold => 0,
        TalkMode::Toggle => 1,
    }
}

/// What the hook decided about one key.
#[derive(Default, PartialEq, Debug)]
struct Outcome {
    events: Vec<HotkeyEvent>,
    /// Keep the key from other apps.
    swallow: bool,
}

/// The hook's own state, which only the hook's thread ever touches.
struct Hook {
    /// Escape discarded a recording, so the rest of that press stays away from other apps too.
    holding_back_escape: bool,
    key: u16,
    state: HoldState,
    confirm: ConfirmKey,
    seen_reset: u32,
    seen_ended: u32,
}

impl Hook {
    fn new(requests: &Requests) -> Self {
        let mut hook = Hook {
            holding_back_escape: false,
            key: requests.key.load(Ordering::Relaxed),
            state: HoldState::new(requests.mode()),
            confirm: ConfirmKey::default(),
            seen_reset: requests.reset.load(Ordering::Acquire),
            seen_ended: requests.ended.load(Ordering::Acquire),
        };
        hook.take_requests(requests);
        hook
    }

    /// Take up whatever was asked since the last key.
    fn take_requests(&mut self, requests: &Requests) {
        let reset = requests.reset.load(Ordering::Acquire);
        if reset != self.seen_reset {
            self.seen_reset = reset;
            self.key = requests.key.load(Ordering::Relaxed);
            self.state = HoldState::new(requests.mode());
        }
        let ended = requests.ended.load(Ordering::Acquire);
        if ended != self.seen_ended {
            self.seen_ended = ended;
            self.state.recording_ended();
        }
        self.confirm
            .set_asking(requests.asking.load(Ordering::Acquire));
    }

    /// One key going down or up. `others_held` says, for the dictation key, whether a modifier or
    /// that key was already down.
    fn handle(
        &mut self,
        requests: &Requests,
        vk: u32,
        is_down: bool,
        others_held: impl FnOnce(u16) -> bool,
    ) -> Outcome {
        self.take_requests(requests);
        let mut outcome = Outcome::default();
        let key = if vk == u32::from(self.key) {
            Key::Hotkey
        } else if vk == u32::from(VK_ESCAPE) {
            Key::Escape
        } else {
            Key::Other
        };
        if key == Key::Escape && self.holding_back_escape {
            self.holding_back_escape = is_down;
            outcome.swallow = true;
            return outcome;
        }
        // Right Ctrl may be answering the question first, whatever the dictation key is.
        let mut for_dictation = true;
        if vk == u32::from(VK_RCONTROL) {
            if is_down {
                for_dictation = self.confirm.key_down(others_held(self.key));
            } else {
                match self.confirm.key_up() {
                    ConfirmUp::ForDictation => {}
                    ConfirmUp::Ignored => for_dictation = false,
                    ConfirmUp::Confirmed => {
                        for_dictation = false;
                        // Answered, so the next press is dictation's even before the shell takes the
                        // question down.
                        requests.asking.store(false, Ordering::Release);
                        outcome.events.push(HotkeyEvent::Confirmed);
                    }
                }
            }
        } else if is_down {
            self.confirm.other_key_down();
        }
        if !for_dictation {
            return outcome;
        }
        let event = if is_down {
            self.state.key_down(key)
        } else {
            self.state.key_up(key)
        };
        if let Some(event) = event {
            outcome.events.push(event);
            // Escape meant to throw away a recording shouldn't also close something in the app being
            // dictated into.
            if key == Key::Escape && event == HotkeyEvent::Cancelled {
                self.holding_back_escape = true;
                outcome.swallow = true;
            }
        }
        outcome
    }
}

thread_local! {
    /// The hook's state and where its events go, on the hook's thread.
    static HOOK: RefCell<Option<(Hook, Sender<HotkeyEvent>)>> = const { RefCell::new(None) };
}

unsafe extern "system" fn keyboard_proc(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for WH_KEYBOARD_LL with HC_ACTION, `data` points to a KBDLLHOOKSTRUCT.
        let info = unsafe { &*(data as *const KBDLLHOOKSTRUCT) };
        let is_down = matches!(message as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        let is_up = matches!(message as u32, WM_KEYUP | WM_SYSKEYUP);
        // Injected keys, including our own Ctrl+V, must not start or cancel anything.
        if info.flags & LLKHF_INJECTED == 0 && (is_down || is_up) {
            let swallow = HOOK.with(|cell| {
                // Only this thread uses it, and nothing in here lets Windows call back in.
                let Ok(mut slot) = cell.try_borrow_mut() else {
                    return false;
                };
                let Some((hook, events)) = slot.as_mut() else {
                    return false;
                };
                let outcome = hook.handle(&REQUESTS, info.vkCode, is_down, others_held);
                for event in outcome.events {
                    let _ = events.send(event);
                }
                outcome.swallow
            });
            if swallow {
                return 1;
            }
        }
    }
    // SAFETY: passing the same arguments along the hook chain.
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, message, data) }
}

/// Whether a modifier or the dictation key is down already, as Right Ctrl goes down. Windows has
/// updated these for every key before the one the hook is looking at.
fn others_held(dictation_key: u16) -> bool {
    // Without allocating, as every key on the machine waits for this hook.
    [VK_SHIFT, VK_LCONTROL, VK_MENU, VK_LWIN, VK_RWIN]
        .into_iter()
        .chain((dictation_key != VK_RCONTROL).then_some(dictation_key))
        // SAFETY: no pointers are involved. The high bit says the key is down.
        .any(|key| unsafe { GetAsyncKeyState(i32::from(key)) } < 0)
}

fn key_for(name: &str) -> u16 {
    HOTKEYS
        .iter()
        .find(|(n, _)| *n == name)
        .map_or(VK_RCONTROL, |(_, key)| *key)
}

/// Install the hook on its own thread, which it needs for its message loop and is called on.
pub fn start(name: &str, mode: TalkMode, events: Sender<HotkeyEvent>) {
    REQUESTS.reset(key_for(name), mode);
    let _ = std::thread::Builder::new()
        .name("hotkey".into())
        .spawn(move || {
            HOOK.with(|cell| *cell.borrow_mut() = Some((Hook::new(&REQUESTS), events)));
            // SAFETY: the hook procedure stays valid for the life of the program, and the message
            // structure is valid for each call.
            unsafe {
                let hook =
                    SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_proc), std::ptr::null_mut(), 0);
                if hook.is_null() {
                    crate::log::error("couldn't install the keyboard hook");
                    return;
                }
                let mut message: MSG = std::mem::zeroed();
                while GetMessageW(&mut message, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
        });
}

pub fn set_key(name: &str) {
    REQUESTS.reset(key_for(name), REQUESTS.mode());
}

pub fn set_mode(mode: TalkMode) {
    REQUESTS.reset(REQUESTS.key.load(Ordering::Relaxed), mode);
}

/// Whether the question whether to record a meeting is on screen, so that Right Ctrl answers it.
pub fn set_asking(asking: bool) {
    REQUESTS.asking.store(asking, Ordering::Release);
}

/// Tell the key's state that a recording ended without it, or never started.
pub fn recording_ended() {
    REQUESTS.ended.fetch_add(1, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_read_as_on_a_german_keyboard_and_are_stored_as_before() {
        assert_eq!(hotkey_label(DEFAULT_HOTKEY), "Strg rechts");
        assert_eq!(hotkey_label("Scroll Lock"), "Rollen");
        assert_eq!(hotkey_label("F8"), "F8");
        assert_eq!(DEFAULT_HOTKEY, "Right Ctrl");
    }
    use HotkeyEvent::*;

    #[test]
    fn hold_and_release() {
        let mut state = HoldState::default();
        assert_eq!(state.key_down(Key::Hotkey), Some(Pressed));
        assert_eq!(state.key_down(Key::Hotkey), None); // auto-repeat
        assert_eq!(state.key_up(Key::Hotkey), Some(Released));
    }

    #[test]
    fn another_key_cancels_and_release_stays_quiet() {
        for key in [Key::Other, Key::Escape] {
            let mut state = HoldState::default();
            state.key_down(Key::Hotkey);
            assert_eq!(state.key_down(key), Some(Cancelled));
            assert_eq!(state.key_down(key), None);
            assert_eq!(state.key_up(Key::Hotkey), None);
            assert_eq!(state.key_down(Key::Hotkey), Some(Pressed));
        }
    }

    #[test]
    fn other_keys_alone_do_nothing() {
        for mode in [TalkMode::Hold, TalkMode::Toggle] {
            let mut state = HoldState::new(mode);
            assert_eq!(state.key_down(Key::Other), None);
            assert_eq!(state.key_down(Key::Escape), None);
            assert_eq!(state.key_up(Key::Other), None);
            assert_eq!(state.key_up(Key::Hotkey), None);
        }
    }

    fn press(state: &mut HoldState) -> Option<HotkeyEvent> {
        assert_eq!(state.key_down(Key::Hotkey), None);
        state.key_up(Key::Hotkey)
    }

    #[test]
    fn one_press_starts_and_the_next_stops() {
        let mut state = HoldState::new(TalkMode::Toggle);
        assert_eq!(press(&mut state), Some(Pressed));
        assert_eq!(press(&mut state), Some(Released));
        assert_eq!(press(&mut state), Some(Pressed));
    }

    #[test]
    fn holding_the_key_down_only_counts_once() {
        let mut state = HoldState::new(TalkMode::Toggle);
        for _ in 0..5 {
            assert_eq!(state.key_down(Key::Hotkey), None);
        }
        assert_eq!(state.key_up(Key::Hotkey), Some(Pressed));
    }

    #[test]
    fn a_shortcut_with_the_key_doesnt_start_or_stop_anything() {
        let mut state = HoldState::new(TalkMode::Toggle);
        state.key_down(Key::Hotkey);
        state.key_down(Key::Other);
        state.key_up(Key::Other);
        assert_eq!(state.key_up(Key::Hotkey), None);

        assert_eq!(press(&mut state), Some(Pressed));
        state.key_down(Key::Hotkey);
        state.key_down(Key::Other);
        assert_eq!(state.key_up(Key::Hotkey), None);
        assert_eq!(press(&mut state), Some(Released));
    }

    #[test]
    fn typing_goes_on_during_a_toggled_recording_and_escape_discards_it() {
        let mut state = HoldState::new(TalkMode::Toggle);
        assert_eq!(press(&mut state), Some(Pressed));
        assert_eq!(state.key_down(Key::Other), None);
        assert_eq!(state.key_up(Key::Other), None);
        assert_eq!(state.key_down(Key::Escape), Some(Cancelled));
        assert_eq!(state.key_down(Key::Escape), None);
        assert_eq!(press(&mut state), Some(Pressed));
    }

    #[test]
    fn a_recording_that_ended_elsewhere_doesnt_swallow_the_next_press() {
        let mut state = HoldState::new(TalkMode::Toggle);
        assert_eq!(press(&mut state), Some(Pressed));
        state.recording_ended();
        assert_eq!(press(&mut state), Some(Pressed));
    }

    #[test]
    fn right_ctrl_alone_confirms_the_question_once() {
        let mut confirm = ConfirmKey::default();
        confirm.set_asking(true);
        assert!(!confirm.key_down(false));
        assert!(!confirm.key_down(false)); // auto-repeat
        assert_eq!(confirm.key_up(), ConfirmUp::Confirmed);
        // The question is answered, so the next press is dictation's again.
        assert!(confirm.key_down(false));
        assert_eq!(confirm.key_up(), ConfirmUp::ForDictation);
    }

    #[test]
    fn right_ctrl_in_a_shortcut_neither_confirms_nor_dictates() {
        let mut confirm = ConfirmKey::default();
        confirm.set_asking(true);
        assert!(!confirm.key_down(false));
        confirm.other_key_down();
        assert_eq!(confirm.key_up(), ConfirmUp::Ignored);
        // Still asking, so a press on its own afterwards does confirm.
        assert!(!confirm.key_down(false));
        assert_eq!(confirm.key_up(), ConfirmUp::Confirmed);
    }

    #[test]
    fn right_ctrl_after_a_key_already_held_doesnt_confirm() {
        let mut confirm = ConfirmKey::default();
        confirm.set_asking(true);
        assert!(!confirm.key_down(true));
        assert_eq!(confirm.key_up(), ConfirmUp::Ignored);
        assert!(!confirm.key_down(false));
        assert_eq!(confirm.key_up(), ConfirmUp::Confirmed);
    }

    #[test]
    fn a_press_held_before_the_question_appeared_doesnt_answer_it() {
        let mut confirm = ConfirmKey::default();
        assert!(confirm.key_down(false));
        confirm.set_asking(true);
        // Auto-repeat of that press still belongs to dictation, and so does letting go.
        assert!(confirm.key_down(false));
        assert_eq!(confirm.key_up(), ConfirmUp::ForDictation);
        assert!(!confirm.key_down(false));
        assert_eq!(confirm.key_up(), ConfirmUp::Confirmed);
    }

    #[test]
    fn without_the_question_right_ctrl_is_left_to_dictation() {
        let mut confirm = ConfirmKey::default();
        assert!(confirm.key_down(false));
        confirm.other_key_down();
        assert_eq!(confirm.key_up(), ConfirmUp::ForDictation);
        assert_eq!(confirm.key_up(), ConfirmUp::ForDictation);
    }

    #[test]
    fn a_question_taken_down_mid_press_isnt_confirmed_and_starts_no_dictation() {
        let mut confirm = ConfirmKey::default();
        confirm.set_asking(true);
        assert!(!confirm.key_down(false));
        confirm.set_asking(false);
        assert_eq!(confirm.key_up(), ConfirmUp::Ignored);
    }

    /// The dictation that Right Ctrl would start, held or toggled, never does while the question is
    /// up, and starts as usual again once it's answered.
    #[test]
    fn the_question_comes_before_dictation_on_right_ctrl() {
        // A press and release, routed as the hook routes them.
        fn tap(confirm: &mut ConfirmKey, state: &mut HoldState) -> Vec<HotkeyEvent> {
            let mut events = Vec::new();
            if confirm.key_down(false) {
                events.extend(state.key_down(Key::Hotkey));
            }
            match confirm.key_up() {
                ConfirmUp::ForDictation => events.extend(state.key_up(Key::Hotkey)),
                ConfirmUp::Ignored => {}
                ConfirmUp::Confirmed => events.push(Confirmed),
            }
            events
        }
        for mode in [TalkMode::Hold, TalkMode::Toggle] {
            let mut confirm = ConfirmKey::default();
            let mut state = HoldState::new(mode);
            confirm.set_asking(true);
            assert_eq!(tap(&mut confirm, &mut state), [Confirmed]);
            let expected: &[HotkeyEvent] = match mode {
                TalkMode::Hold => &[Pressed, Released],
                TalkMode::Toggle => &[Pressed],
            };
            assert_eq!(tap(&mut confirm, &mut state), expected);
        }
    }

    fn hook_with(key: u16, mode: TalkMode) -> (Requests, Hook) {
        let requests = Requests::new();
        requests.reset(key, mode);
        let hook = Hook::new(&requests);
        (requests, hook)
    }

    /// A key going down then up, with nothing else held, and the events that came of it.
    fn tap(hook: &mut Hook, requests: &Requests, key: u16) -> Vec<HotkeyEvent> {
        let mut events = hook
            .handle(requests, u32::from(key), true, |_| false)
            .events;
        events.extend(
            hook.handle(requests, u32::from(key), false, |_| false)
                .events,
        );
        events
    }

    #[test]
    fn a_new_key_or_mode_from_another_thread_applies_from_the_next_key() {
        let (requests, mut hook) = hook_with(VK_F9, TalkMode::Hold);
        assert_eq!(tap(&mut hook, &requests, VK_F9), [Pressed, Released]);
        requests.reset(VK_F8, TalkMode::Toggle);
        assert_eq!(tap(&mut hook, &requests, VK_F9), []);
        assert_eq!(tap(&mut hook, &requests, VK_F8), [Pressed]);
        assert_eq!(tap(&mut hook, &requests, VK_F8), [Released]);
    }

    #[test]
    fn a_recording_ended_elsewhere_reaches_the_hook_at_its_next_key() {
        let (requests, mut hook) = hook_with(VK_F9, TalkMode::Toggle);
        assert_eq!(tap(&mut hook, &requests, VK_F9), [Pressed]);
        requests.ended.fetch_add(1, Ordering::Release);
        assert_eq!(tap(&mut hook, &requests, VK_F9), [Pressed]);
        // Taken up once only.
        assert_eq!(tap(&mut hook, &requests, VK_F9), [Released]);
    }

    #[test]
    fn the_question_asked_from_another_thread_is_answered_once_by_the_hook() {
        let (requests, mut hook) = hook_with(VK_RCONTROL, TalkMode::Hold);
        requests.asking.store(true, Ordering::Release);
        assert_eq!(tap(&mut hook, &requests, VK_RCONTROL), [Confirmed]);
        // The hook took the question down itself, so the next press dictates at once.
        assert!(!requests.asking.load(Ordering::Acquire));
        assert_eq!(tap(&mut hook, &requests, VK_RCONTROL), [Pressed, Released]);
    }

    #[test]
    fn right_ctrl_with_a_key_already_held_reaches_the_hook_as_no_answer() {
        let (requests, mut hook) = hook_with(VK_F9, TalkMode::Hold);
        requests.asking.store(true, Ordering::Release);
        let rctrl = u32::from(VK_RCONTROL);
        assert!(
            hook.handle(&requests, rctrl, true, |_| true)
                .events
                .is_empty()
        );
        assert!(
            hook.handle(&requests, rctrl, false, |_| false)
                .events
                .is_empty()
        );
        assert!(requests.asking.load(Ordering::Acquire));
    }

    #[test]
    fn escape_that_discards_a_dictation_is_kept_from_other_apps_until_let_go() {
        let (requests, mut hook) = hook_with(VK_F9, TalkMode::Toggle);
        let escape = u32::from(VK_ESCAPE);
        assert_eq!(tap(&mut hook, &requests, VK_F9), [Pressed]);
        let down = hook.handle(&requests, escape, true, |_| false);
        assert_eq!(down.events, [Cancelled]);
        assert!(down.swallow);
        assert!(hook.handle(&requests, escape, true, |_| false).swallow);
        assert!(hook.handle(&requests, escape, false, |_| false).swallow);
        // The next Escape is the app's again.
        assert!(!hook.handle(&requests, escape, true, |_| false).swallow);
    }

    #[test]
    fn unknown_names_fall_back_to_right_ctrl() {
        assert_eq!(key_for("F9"), VK_F9);
        assert_eq!(key_for("nonsense"), VK_RCONTROL);
    }
}
