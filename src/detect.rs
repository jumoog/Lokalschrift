//! Noticing when a Teams meeting starts and ends, from which apps Windows says are using audio.
//!
//! This only asks Windows about audio sessions and running programs. It hears nothing, needs no
//! setup in Teams, and starts no recording by itself: starting one always takes a click, since the
//! people in the meeting have to agree to it.

use std::collections::HashMap;
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::{
    AudioSessionStateActive, DEVICE_STATE_ACTIVE, EDataFlow, IAudioSessionControl2,
    IAudioSessionManager2, IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, eCapture,
    eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
};
use windows::core::Interface;
use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};

/// Programs that are Teams. Its helpers, such as its web view, are found through their parents.
const TEAMS_PROGRAMS: [&str; 3] = ["ms-teams.exe", "teams.exe", "msteams.exe"];
const CHECK_EVERY: Duration = Duration::from_secs(3);
/// The microphone has to stay open this long, so that a moment's use doesn't count as a meeting.
const START_SECONDS: f64 = 5.0;
/// How long Teams has to use no audio at all before the meeting counts as over, so that switching
/// devices or a quiet moment doesn't end a recording.
const END_SECONDS: f64 = 60.0;
/// How far up to follow parents. Enough for any real process tree, and it ends any loop.
const MAX_PARENTS: usize = 8;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum WatchEvent {
    Started,
    Ended,
}

/// Decides when a meeting starts and ends from what Teams is doing with audio over time.
///
/// Opening the microphone starts one. Only using no audio at all ends one, because the microphone
/// may close while someone is muted, while the sound of the meeting keeps playing.
#[derive(Default)]
pub struct MeetingWatch {
    in_meeting: bool,
    capturing_since: Option<f64>,
    last_audio: f64,
}

impl MeetingWatch {
    pub fn update(&mut self, now: f64, capture: bool, render: bool) -> Option<WatchEvent> {
        if !self.in_meeting {
            if !capture {
                self.capturing_since = None;
                return None;
            }
            let since = *self.capturing_since.get_or_insert(now);
            if now - since < START_SECONDS {
                return None;
            }
            self.in_meeting = true;
            self.last_audio = now;
            return Some(WatchEvent::Started);
        }
        if capture || render {
            self.last_audio = now;
            return None;
        }
        if now - self.last_audio < END_SECONDS {
            return None;
        }
        self.in_meeting = false;
        self.capturing_since = None;
        Some(WatchEvent::Ended)
    }
}

/// Each running program's parent and lower-case file name, by process id.
pub(crate) type Processes = HashMap<u32, (u32, String)>;

pub(crate) fn processes() -> Processes {
    let mut found = HashMap::new();
    // SAFETY: the structure is sized as the calls require, and the snapshot is closed here.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return found;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot, &mut entry) != 0;
        while more {
            let length = entry
                .szExeFile
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..length]).to_lowercase();
            found.insert(entry.th32ProcessID, (entry.th32ParentProcessID, name));
            more = Process32NextW(snapshot, &mut entry) != 0;
        }
        CloseHandle(snapshot);
    }
    found
}

/// Whether a process is Teams or was started by it.
pub(crate) fn belongs_to_teams(pid: u32, processes: &Processes) -> bool {
    let mut current = pid;
    for _ in 0..MAX_PARENTS {
        let Some((parent, name)) = processes.get(&current) else {
            return false;
        };
        if TEAMS_PROGRAMS.contains(&name.as_str()) {
            return true;
        }
        current = *parent;
    }
    false
}

/// Whether a session's identifier, which holds its program's path, names Teams. A session shared by
/// several processes has no single process id to look up.
fn identifier_names_teams(identifier: &str) -> bool {
    let identifier = identifier.to_lowercase();
    TEAMS_PROGRAMS
        .iter()
        .any(|program| identifier.contains(&format!("\\{program}%")))
}

/// Something using audio right now.
pub struct AudioUse {
    pub pid: u32,
    /// Whether it's recording rather than playing.
    pub capture: bool,
    pub named_teams: bool,
    /// Whether it's muted in the Windows volume mixer.
    pub muted: bool,
}

/// Finds out what is using audio. Keeps its system object, as this runs every few seconds.
pub struct AudioSessions {
    enumerator: IMMDeviceEnumerator,
}

impl AudioSessions {
    /// The calling thread stays set up for COM from here on.
    pub fn new() -> windows::core::Result<Self> {
        // SAFETY: setting up this thread, then creating a system object with no outer object. Being
        // set up already isn't a problem.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            Ok(AudioSessions {
                enumerator: CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?,
            })
        }
    }

    fn add_uses(
        &self,
        flow: EDataFlow,
        capture: bool,
        uses: &mut Vec<AudioUse>,
    ) -> windows::core::Result<()> {
        // SAFETY: these are COM calls on valid interfaces, on a thread with COM set up, and the
        // identifier is freed once it's copied.
        unsafe {
            let devices = self
                .enumerator
                .EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
            for index in 0..devices.GetCount()? {
                // A device can go away between these calls, which says nothing about the others.
                let sessions = devices.Item(index).and_then(|device| {
                    device
                        .Activate::<IAudioSessionManager2>(CLSCTX_ALL, None)?
                        .GetSessionEnumerator()
                });
                let Ok(sessions) = sessions else { continue };
                for session in 0..sessions.GetCount().unwrap_or(0) {
                    let Ok(control) = sessions.GetSession(session) else {
                        continue;
                    };
                    if control.GetState().ok() != Some(AudioSessionStateActive) {
                        continue;
                    }
                    let Ok(details) = control.cast::<IAudioSessionControl2>() else {
                        continue;
                    };
                    let named_teams = details.GetSessionIdentifier().is_ok_and(|raw| {
                        let identifier = raw.to_string().unwrap_or_default();
                        CoTaskMemFree(Some(raw.as_ptr().cast()));
                        identifier_names_teams(&identifier)
                    });
                    let muted = control
                        .cast::<ISimpleAudioVolume>()
                        .and_then(|volume| volume.GetMute())
                        .is_ok_and(|muted| muted.as_bool());
                    uses.push(AudioUse {
                        pid: details.GetProcessId().unwrap_or(0),
                        capture,
                        named_teams,
                        muted,
                    });
                }
            }
        }
        Ok(())
    }

    /// Everything recording audio right now.
    pub fn capture_uses(&self) -> windows::core::Result<Vec<AudioUse>> {
        let mut uses = Vec::new();
        self.add_uses(eCapture, true, &mut uses)?;
        Ok(uses)
    }

    /// Everything using audio right now.
    pub fn uses(&self) -> windows::core::Result<Vec<AudioUse>> {
        let mut uses = Vec::new();
        self.add_uses(eCapture, true, &mut uses)?;
        self.add_uses(eRender, false, &mut uses)?;
        Ok(uses)
    }
}

/// Which processes count as Teams, remembered as long as they're using audio. The answer for a
/// process doesn't change, so this only looks through all programs when a new one starts using
/// audio. Forgetting the others also means a reused process id gets looked at again.
#[derive(Default)]
pub(crate) struct TeamsProcesses {
    known: HashMap<u32, bool>,
}

impl TeamsProcesses {
    pub(crate) fn update(&mut self, uses: &[AudioUse], running: impl FnOnce() -> Processes) {
        self.known
            .retain(|pid, _| uses.iter().any(|u| u.pid == *pid));
        if uses.iter().any(|u| !self.known.contains_key(&u.pid)) {
            let running = running();
            for used in uses {
                self.known
                    .entry(used.pid)
                    .or_insert_with(|| belongs_to_teams(used.pid, &running));
            }
        }
    }

    pub(crate) fn is_teams(&self, used: &AudioUse) -> bool {
        used.named_teams || self.known.get(&used.pid).copied().unwrap_or(false)
    }
}

/// Watch for Teams meetings on a thread of their own, for the life of the program.
pub fn start(mut on_event: impl FnMut(WatchEvent) + Send + 'static) {
    let _ = std::thread::Builder::new()
        .name("meeting-watch".into())
        .spawn(move || {
            let sessions = match AudioSessions::new() {
                Ok(sessions) => sessions,
                Err(error) => {
                    crate::log::warn(&format!("can't check audio sessions: {error}"));
                    return;
                }
            };
            let started = Instant::now();
            let mut watch = MeetingWatch::default();
            let mut teams = TeamsProcesses::default();
            let mut failing = false;
            loop {
                match sessions.uses() {
                    Ok(uses) => {
                        failing = false;
                        teams.update(&uses, processes);
                        let active = |capture: bool| {
                            uses.iter()
                                .any(|u| u.capture == capture && teams.is_teams(u))
                        };
                        let now = started.elapsed().as_secs_f64();
                        if let Some(event) = watch.update(now, active(true), active(false)) {
                            on_event(event);
                        }
                    }
                    Err(error) => {
                        // Once per outage, since this repeats every few seconds.
                        if !failing {
                            crate::log::warn(&format!("couldn't check audio sessions: {error}"));
                        }
                        failing = true;
                    }
                }
                std::thread::sleep(CHECK_EVERY);
            }
        });
}

/// What's using audio right now, for checking this works on a machine: program name, whether it's
/// recording, and whether it counts as Teams.
pub fn list() -> windows::core::Result<Vec<(String, bool, bool)>> {
    let uses = AudioSessions::new()?.uses()?;
    let running = processes();
    Ok(uses
        .into_iter()
        .map(|used| {
            let name = running
                .get(&used.pid)
                .map_or_else(|| used.pid.to_string(), |p| p.1.clone());
            let teams = used.named_teams || belongs_to_teams(used.pid, &running);
            (name, used.capture, teams)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use WatchEvent::*;

    fn tree(items: &[(u32, u32, &str)]) -> Processes {
        items
            .iter()
            .map(|(pid, parent, name)| (*pid, (*parent, name.to_string())))
            .collect()
    }

    #[test]
    fn teams_and_its_helpers_count_and_others_dont() {
        let running = tree(&[
            (1, 0, "explorer.exe"),
            (10, 1, "ms-teams.exe"),
            (11, 10, "msedgewebview2.exe"),
            (12, 11, "msedgewebview2.exe"),
            (20, 1, "msedgewebview2.exe"),
            (30, 1, "zoom.exe"),
        ]);
        assert!(belongs_to_teams(10, &running));
        assert!(belongs_to_teams(12, &running));
        assert!(!belongs_to_teams(20, &running));
        assert!(!belongs_to_teams(30, &running));
        assert!(!belongs_to_teams(99, &running));
    }

    #[test]
    fn a_session_shared_by_processes_is_known_by_its_program() {
        assert!(identifier_names_teams(
            r"{0.0.1.00000000}.{abc}|\Device\HarddiskVolume3\Program Files\WindowsApps\MSTeams\ms-teams.exe%b{def}"
        ));
        assert!(identifier_names_teams(r"x|\Device\C\TEAMS.EXE%b{def}"));
        assert!(!identifier_names_teams(
            r"x|\Device\C\not-ms-teams.exe%b{def}"
        ));
        assert!(!identifier_names_teams(r"x|\Device\C\spotify.exe%b{def}"));
        assert!(!identifier_names_teams(""));
    }

    fn using(pid: u32) -> AudioUse {
        AudioUse {
            pid,
            capture: true,
            named_teams: false,
            muted: false,
        }
    }

    #[test]
    fn programs_are_only_looked_up_when_a_new_one_uses_audio() {
        let mut teams = TeamsProcesses::default();
        let running = tree(&[(10, 1, "ms-teams.exe"), (30, 1, "zoom.exe")]);
        let mut lookups = 0;
        let mut update = |teams: &mut TeamsProcesses, uses: &[AudioUse]| {
            teams.update(uses, || {
                lookups += 1;
                running.clone()
            });
        };
        update(&mut teams, &[using(10), using(30)]);
        update(&mut teams, &[using(10), using(30)]);
        update(&mut teams, &[using(30)]);
        assert!(!teams.is_teams(&using(10)));
        assert!(!teams.is_teams(&using(30)));
        // Gone and back again, as a reused process id could be.
        update(&mut teams, &[using(10)]);
        assert!(teams.is_teams(&using(10)));
        assert_eq!(lookups, 2);
    }

    #[test]
    fn a_loop_of_parents_ends() {
        let running = tree(&[(1, 2, "a.exe"), (2, 1, "b.exe")]);
        assert!(!belongs_to_teams(1, &running));
    }

    #[test]
    fn a_meeting_starts_once_the_microphone_stays_open() {
        let mut watch = MeetingWatch::default();
        assert_eq!(watch.update(0.0, true, false), None);
        assert_eq!(watch.update(3.0, true, false), None);
        assert_eq!(watch.update(6.0, true, false), Some(Started));
        assert_eq!(watch.update(9.0, true, true), None);
    }

    #[test]
    fn a_moment_on_the_microphone_or_only_sound_isnt_a_meeting() {
        let mut watch = MeetingWatch::default();
        assert_eq!(watch.update(0.0, true, false), None);
        assert_eq!(watch.update(3.0, false, false), None);
        assert_eq!(watch.update(6.0, true, false), None);
        assert_eq!(watch.update(9.0, false, true), None);
        assert_eq!(watch.update(99.0, false, true), None);
    }

    #[test]
    fn being_muted_doesnt_end_a_meeting() {
        let mut watch = MeetingWatch::default();
        watch.update(0.0, true, true);
        assert_eq!(watch.update(6.0, true, true), Some(Started));
        assert_eq!(watch.update(100.0, false, true), None);
        assert_eq!(watch.update(1000.0, false, true), None);
    }

    #[test]
    fn a_meeting_ends_after_a_minute_without_audio_and_can_start_again() {
        let mut watch = MeetingWatch::default();
        watch.update(0.0, true, true);
        assert_eq!(watch.update(6.0, true, true), Some(Started));
        assert_eq!(watch.update(10.0, false, false), None);
        assert_eq!(watch.update(60.0, false, false), None);
        // Audio coming back in time means it never ended.
        assert_eq!(watch.update(61.0, true, true), None);
        assert_eq!(watch.update(120.0, false, false), None);
        assert_eq!(watch.update(122.0, false, false), Some(Ended));
        assert_eq!(watch.update(123.0, false, false), None);
        assert_eq!(watch.update(200.0, true, false), None);
        assert_eq!(watch.update(206.0, true, false), Some(Started));
    }
}
