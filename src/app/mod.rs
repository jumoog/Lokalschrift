//! The app's controller: everything that happens between a key press and text on screen, and
//! between a recording and its transcript and summary. It runs on its own thread, so it keeps
//! working while the main window is hidden.

use crate::audio_math::SAMPLE_RATE;
use crate::capture::{MeetingRecorder, Recorder};
use crate::detect::{self, WatchEvent};
use crate::diarize::Diarizer;
use crate::hotkey::{self, HotkeyEvent, TalkMode};
use crate::import::decode_to_track;
use crate::insert::{focused_window, paste_text};
use crate::llm::Summarizer;
use crate::meetings::{Phrase, SYSTEM_FILE, Utterance, VoicePrint};
use crate::models::{SPEECH_BASE, SPEECH_NPU, manifest};
use crate::pipeline::{Transcriber, process_meeting_with};
use crate::secure::{DATABASE_FILE, Keys, encrypt_existing_audio};
use crate::settings::{
    self, SummaryEngine, after_paste, chosen_speaker_model, chosen_speech_model,
    follows_teams_mute, meetings_written_first, offers_recording, polishes_dictation,
    recognizes_voices, server_settings, set_talk_mode, summary_engine, talk_mode,
};
use crate::shell::{self, Color, Command, MenuChoice, OfferEnd};
use crate::speech::{self, Recognizer, Speech};
use crate::store::{Store, apply_dictionary};
use crate::summary::{transcript_lines, worth_polishing};
use crate::teams_mute;
use crate::unlock::{self, Outcome};
use anyhow::{Context, Result, anyhow};
use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError};
use std::time::Instant;

mod downloads;
mod workers;

pub use downloads::{MODEL_PACKS, ModelPack, download_models};

use workers::{LlmJob, MeetingJob, SpeechJob, llm_thread, meeting_thread, speech_thread};

/// Shorter holds are treated as an accidental tap, not a dictation.
const MIN_HOLD_SECONDS: f64 = 0.25;

/// A toggled recording has no finger on a key to say it's still wanted. This keeps a forgotten one from
/// leaving the microphone open.
const TOGGLED_RECORDING_LIMIT: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// A dictation on its way to being rewritten.
pub struct Dictation {
    pub text: String,
    pub audio_seconds: f64,
    pub process_seconds: f64,
    pub device: String,
    /// The window it was spoken into.
    pub target: Option<isize>,
}

/// Whether text that took a while may still be pasted: only into the window it was spoken into, as
/// pasting into whatever is in front now could send it somewhere else entirely.
fn may_paste_late(target: Option<isize>, focused: isize) -> bool {
    target == Some(focused)
}

/// What the offer to record a Teams meeting means at each moment.
#[derive(Default)]
struct TeamsOffer {
    in_meeting: bool,
    /// The recording came from the offer, so it ends with the meeting. One started by hand is left
    /// for the user to stop.
    recording_from_offer: bool,
}

impl TeamsOffer {
    /// A meeting started. Whether to offer, given whether something is being recorded already.
    fn meeting_started(&mut self, recording: bool) -> bool {
        self.in_meeting = true;
        !recording
    }

    /// A meeting ended. Whether to stop the recording.
    fn meeting_ended(&mut self) -> bool {
        self.in_meeting = false;
        std::mem::take(&mut self.recording_from_offer)
    }

    /// The offer was clicked. Whether to record: the notification can outlive the meeting, and the
    /// user may have started recording since.
    fn accepted(&self, recording: bool) -> bool {
        self.in_meeting && !recording
    }

    fn recording_started_from_offer(&mut self) {
        self.recording_from_offer = true;
    }

    fn recording_stopped(&mut self) {
        self.recording_from_offer = false;
    }
}

/// What the window needs to show. The controller updates it, and the window reads it.
#[derive(Default)]
pub struct UiState {
    pub device: String,
    pub progress: HashMap<i64, String>,
    pub summary_progress: HashMap<i64, String>,
    pub summarizing: HashSet<i64>,
    pub summary_notes: HashMap<i64, String>,
    pub recording_id: Option<i64>,
    pub recording_since: Option<Instant>,
    /// You left the microphone out of the running meeting recording.
    pub muted: bool,
    /// The running meeting recording leaves out the microphone because you're muted in Teams.
    pub teams_muted: bool,
    /// Selected people count for the next recording; the tray menu also reads this.
    pub people: Option<i64>,
    pub select: Option<i64>,
    /// Models being downloaded from Settings, with how far along each is.
    pub downloads: HashMap<ModelPack, String>,
    /// Why a download from Settings failed, until it's tried again.
    pub download_notes: HashMap<ModelPack, String>,
    /// The speech model runs on the NPU, so Parakeet needs its full-precision encoder too.
    pub uses_npu: bool,
}

/// What the window needs, over a store of its own, already signed in.
#[cfg(test)]
pub(crate) fn shared_for_tests(directory: &Path) -> Arc<Shared> {
    let (events, _) = mpsc::channel();
    Arc::new(Shared {
        store: Mutex::new(Store::open(&directory.join(DATABASE_FILE), &[1; 32]).unwrap()),
        data_dir: directory.to_path_buf(),
        meetings_dir: directory.join("meetings"),
        models_dir: directory.join("models"),
        runtime_dir: directory.join("runtime"),
        keys: Keys {
            database: [1; 32],
            audio: [2; 32],
        },
        ui: Mutex::new(UiState::default()),
        generation: AtomicU64::new(0),
        repaint: Mutex::new(None),
        events,
        window: AtomicIsize::new(0),
        polish_ready: AtomicBool::new(false),
        locked: AtomicBool::new(false),
        verifying: AtomicBool::new(false),
    })
}

pub struct Shared {
    pub store: Mutex<Store>,
    pub data_dir: PathBuf,
    pub meetings_dir: PathBuf,
    pub models_dir: PathBuf,
    pub runtime_dir: PathBuf,
    pub keys: Keys,
    pub ui: Mutex<UiState>,
    /// Goes up whenever stored data changes, so the window knows to reload.
    pub generation: AtomicU64,
    /// Wakes the window to draw again, once it exists. Background threads call it whenever what it shows
    /// may have changed.
    pub repaint: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    pub events: Sender<Event>,
    /// The main window, once it exists, or 0. Kept instead of searched for, because asking Windows for
    /// a window's title waits on the thread that owns it, and a thread busy loading a model won't answer.
    pub window: AtomicIsize,
    /// The language model is loaded and free, so a dictation can be rewritten without a long wait.
    pub polish_ready: AtomicBool,
    /// Whoever is here hasn't confirmed who they are, so the window shows nothing.
    pub locked: AtomicBool,
    /// A prompt to confirm who's there is already open.
    pub verifying: AtomicBool,
}

impl Shared {
    pub fn store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The store if it's free right now, for what mustn't wait, such as drawing the window.
    pub fn try_store(&self) -> Option<MutexGuard<'_, Store>> {
        match self.store.try_lock() {
            Ok(store) => Some(store),
            Err(TryLockError::Poisoned(error)) => Some(error.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }

    pub fn ui_state(&self) -> MutexGuard<'_, UiState> {
        self.ui.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn touch(&self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.request_repaint();
    }

    pub fn request_repaint(&self) {
        if let Some(wake) = self
            .repaint
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            wake();
        }
    }

    pub fn meeting_dir(&self, id: i64) -> PathBuf {
        self.meetings_dir.join(id.to_string())
    }

    pub fn language_model_ready(&self) -> bool {
        manifest::LLM.is_present(&self.models_dir)
    }
}

pub enum Event {
    Hotkey(HotkeyEvent),
    Menu(MenuChoice),
    Loaded(String),
    LoadProgress(String),
    LoadFailed(String),
    Transcribed {
        text: String,
        audio_seconds: f64,
        process_seconds: f64,
        device: String,
    },
    TranscribeFailed(String),
    MeetingProgress(i64, String),
    MeetingDone {
        id: i64,
        utterances: Vec<Utterance>,
        voices: Vec<VoicePrint>,
        model: &'static str,
    },
    MeetingFailed(i64, String),
    SummaryProgress(i64, String),
    SummaryDone(i64, String),
    SummaryFailed(i64, String),
    ToggleMeeting,
    ToggleMute,
    /// Whether you're muted in Teams, or `None` if that can't be read.
    /// For the recording the watcher was told to look for.
    TeamsMute(u64, Option<bool>),
    /// Following Teams' mute was turned on or off in Settings.
    FollowTeamsMuteChanged,
    /// A backup is unpacked, so Lokalschrift restarts to put it in place.
    RestartToRestore,
    Import(String),
    Retry(i64),
    Delete(i64),
    Summarize(i64),
    SetHotkey(String),
    /// A different speech model was chosen in Settings.
    SpeechModelChanged,
    SetTalkMode(TalkMode),
    RecordingLimit(u64),
    TeamsMeeting(WatchEvent),
    PolishChanged,
    Polished {
        dictation: Dictation,
        rewritten: Option<String>,
    },
}

/// Run a job, turning a panic into an error, so one bad job can't stop the jobs after it.
fn guarded<T>(job: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(job)).unwrap_or_else(|_| {
        Err(anyhow!(
            "Lokalschrift ist dabei auf einen internen Fehler gestoßen"
        ))
    })
}

/// Save a finished transcript, then remove its audio unless the user keeps it. A transcript that
/// couldn't be saved keeps its audio, since that's the only way to make it again.
fn store_transcript(
    store: &mut Store,
    directory: &Path,
    id: i64,
    utterances: Vec<Utterance>,
) -> Result<()> {
    let words = store.dictionary().unwrap_or_default();
    let corrected: Vec<Utterance> = utterances
        .into_iter()
        .map(|u| Utterance {
            text: apply_dictionary(&u.text, &words),
            ..u
        })
        .collect();
    store.finish_meeting(id, &corrected)?;
    if settings::keeps_meeting_audio(store).is_ok_and(|keep| !keep) {
        let _ = std::fs::remove_dir_all(directory);
    }
    Ok(())
}

/// Open the window, once whoever is here has confirmed who they are. This has a thread of its own and
/// goes past the controller, so that it works whatever else Lokalschrift is busy with.
pub fn open_window(shared: &Arc<Shared>) {
    let locked = shared.locked.load(Ordering::SeqCst);
    // A second click while the prompt is open shouldn't open another.
    if locked && shared.verifying.swap(true, Ordering::SeqCst) {
        return;
    }
    let thread_shared = Arc::clone(shared);
    let started = std::thread::Builder::new()
        .name("open".into())
        .spawn(move || {
            let shared = thread_shared;
            if !locked {
                crate::ui::show_window(&shared);
                return;
            }
            // The prompt belongs to the tray, which is still starting if Lokalschrift just was.
            for _ in 0..50 {
                if shell::tray_window().is_some() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            let outcome = match shell::tray_window() {
                Some(owner) => guarded(|| Ok(unlock::verify(owner)))
                    .unwrap_or_else(|error| Outcome::Problem(error.to_string())),
                None => Outcome::Problem(
                    "Das Tray-Symbol von Lokalschrift ist noch nicht bereit.".to_string(),
                ),
            };
            shared.verifying.store(false, Ordering::SeqCst);
            match outcome {
                Outcome::Verified => {
                    shared.locked.store(false, Ordering::SeqCst);
                    crate::ui::show_window(&shared);
                }
                Outcome::Declined => {
                    crate::log::info("opening the window was declined at the sign-in prompt");
                }
                Outcome::Problem(message) => {
                    crate::log::warn("the sign-in prompt couldn't confirm who's there");
                    shell::send(Command::Notify(message));
                }
            }
        });
    if started.is_err() {
        shared.verifying.store(false, Ordering::SeqCst);
    }
}

struct Controller {
    shared: Arc<Shared>,
    recorder: Recorder,
    speech: Sender<SpeechJob>,
    meetings: Sender<MeetingJob>,
    llm: Sender<LlmJob>,
    /// Which recording is running, so that an old time limit can't stop a later one.
    recording_number: u64,
    /// The window each dictation on its way was spoken into, oldest first, or nothing if it's only for
    /// History.
    paste_targets: VecDeque<Option<isize>>,
    rewriting: usize,
    meeting_recorder: Option<MeetingRecorder>,
    teams_offer: TeamsOffer,
    /// Tells the Teams mute watcher which recording to look for, or 0 not to look: while a meeting
    /// is recorded and Teams' mute is followed.
    teams_watch: Arc<AtomicU64>,
    /// Counts meeting recordings, so that each gets a number of its own for the watcher.
    meeting_number: u64,
    /// What the watcher last said for the recording it's watching now.
    teams_reading: Option<bool>,
    recording: bool,
    ready: bool,
    load_failed: bool,
    pending: usize,
    started_at: Instant,
    device: String,
    summary_sources: HashMap<i64, Vec<String>>,
}

impl Controller {
    fn update_icon(&self) {
        let color = if self.recording || self.meeting_recorder.is_some() {
            Color::Accent
        } else if self.ready {
            Color::Idle
        } else {
            Color::Busy
        };
        shell::send(Command::Icon(color));
    }

    fn settle(&self) {
        if self.recording {
            return;
        }
        if self.pending > 0 {
            let text = if self.rewriting == self.pending {
                "Rewriting…"
            } else if self.ready {
                "Transcribing…"
            } else {
                "Modell wird geladen…"
            };
            shell::send(Command::ShowMessage {
                text: text.to_string(),
                color: Color::Busy,
                hide_after_ms: 0,
            });
        } else {
            shell::send(Command::HideOverlay);
        }
    }

    fn message(&self, text: &str, color: Color, ms: u32) {
        shell::send(Command::ShowMessage {
            text: text.to_string(),
            color,
            hide_after_ms: ms,
        });
    }

    fn start_recording(&mut self) {
        if self.load_failed {
            hotkey::recording_ended();
            self.message("Spracherkennung nicht verfügbar", Color::Accent, 3000);
            return;
        }
        if let Err(error) = self.recorder.start() {
            hotkey::recording_ended();
            crate::log::warn("could not open the microphone");
            self.message("Mikrofon nicht verfügbar", Color::Accent, 3000);
            shell::send(Command::Notify(format!(
                "Das Mikrofon konnte nicht geöffnet werden: {error}"
            )));
            return;
        }
        self.recording = true;
        self.recording_number += 1;
        if talk_mode(&self.shared.store()) == TalkMode::Toggle {
            let events = self.shared.events.clone();
            let number = self.recording_number;
            std::thread::spawn(move || {
                std::thread::sleep(TOGGLED_RECORDING_LIMIT);
                let _ = events.send(Event::RecordingLimit(number));
            });
        }
        self.started_at = Instant::now();
        self.update_icon();
        shell::send(Command::ShowBars);
    }

    fn finish_recording(&mut self) -> Option<Vec<f32>> {
        if !self.recording {
            return None;
        }
        self.recording = false;
        self.update_icon();
        Some(self.recorder.stop())
    }

    /// End a recording. With no window to paste into, the text only goes to History.
    fn stop_recording(&mut self, target: Option<isize>) {
        let Some(audio) = self.finish_recording() else {
            return;
        };
        if self.started_at.elapsed().as_secs_f64() < MIN_HOLD_SECONDS || audio.is_empty() {
            self.settle();
            return;
        }
        self.pending += 1;
        self.settle();
        self.paste_targets.push_back(target);
        let _ = self.speech.send(SpeechJob::Dictation(audio));
    }

    fn on_transcribed(
        &mut self,
        text: String,
        audio_seconds: f64,
        process_seconds: f64,
        device: String,
    ) {
        let target = self.paste_targets.pop_front().flatten();
        let words = self.shared.store().dictionary().unwrap_or_default();
        let text = apply_dictionary(&text, &words).trim().to_string();
        if text.is_empty() {
            self.pending = self.pending.saturating_sub(1);
            if !self.recording {
                self.message("Keine Sprache erkannt", Color::Busy, 1500);
            }
            return;
        }
        let dictation = Dictation {
            text,
            audio_seconds,
            process_seconds,
            device,
            target,
        };
        // Stays pending until it's rewritten. If the model isn't free, this doesn't wait for it.
        if polishes_dictation(&self.shared.store())
            && self.shared.polish_ready.load(Ordering::Relaxed)
            && worth_polishing(&dictation.text)
        {
            self.rewriting += 1;
            self.settle();
            match self.llm.send(LlmJob::Polish(dictation)) {
                Ok(()) => return,
                Err(failed) => {
                    self.rewriting -= 1;
                    if let LlmJob::Polish(dictation) = failed.0 {
                        self.pending = self.pending.saturating_sub(1);
                        self.deliver(dictation, None, false);
                    }
                    return;
                }
            }
        }
        self.pending = self.pending.saturating_sub(1);
        self.deliver(dictation, None, false);
    }

    /// Save a finished dictation and paste it. `late` means time has passed since it was spoken.
    fn deliver(&mut self, dictation: Dictation, rewritten: Option<String>, late: bool) {
        let Dictation {
            text: spoken,
            audio_seconds,
            process_seconds,
            device,
            target,
        } = dictation;
        let words = self.shared.store().dictionary().unwrap_or_default();
        let rewritten = rewritten
            .map(|text| apply_dictionary(&text, &words))
            .filter(|text| *text != spoken);
        let saved = match &rewritten {
            Some(text) => self.shared.store().add_rewritten_history(
                text,
                &spoken,
                audio_seconds,
                process_seconds,
                &device,
            ),
            None => {
                self.shared
                    .store()
                    .add_history(&spoken, audio_seconds, process_seconds, &device)
            }
        };
        if let Err(error) = saved {
            crate::log::error(&format!("couldn't save to history: {error}"));
        }
        self.shared.touch();
        let text = rewritten.as_deref().unwrap_or(&spoken);
        let can_paste = !late || may_paste_late(target, focused_window());
        let clipboard_after = after_paste(&self.shared.store());
        // No window means it was only ever meant for History, and whoever asked for that said so.
        if target.is_none() {
        } else if !can_paste {
            shell::send(Command::Notify(
                "Das Fenster hat gewechselt, bevor der Text fertig war, deshalb wurde er nicht eingefügt. Er steht im Verlauf."
                    .to_string(),
            ));
        } else if let Err(error) = paste_text(&format!("{text} "), clipboard_after) {
            crate::log::warn(&format!("pasting failed: {error}"));
            shell::send(Command::Notify(
                "Der Text konnte nicht eingefügt werden. Er steht im Verlauf.".to_string(),
            ));
        }
        self.settle();
    }

    fn queue_meeting(&self, id: i64) {
        let Ok(Some(meeting)) = self.shared.store().meeting(id) else {
            return;
        };
        // An interrupted recording legitimately has a cut-off end. Imports and sealed recordings don't.
        let require_complete = meeting.import_path.is_some() || meeting.audio_sealed;
        let _ = self.meetings.send(MeetingJob {
            id,
            import_path: meeting.import_path,
            num_speakers: meeting.num_speakers,
            require_complete,
        });
    }

    fn start_meeting(&mut self) {
        let title = format!("Meeting {}", chrono::Local::now().format("%d.%m.%Y %H:%M"));
        let people = self.shared.ui_state().people;
        let id = match self
            .shared
            .store()
            .create_meeting(&title, "recording", None, people)
        {
            Ok(id) => id,
            Err(error) => {
                shell::send(Command::Notify(format!(
                    "Die Aufnahme konnte nicht gestartet werden: {error}"
                )));
                return;
            }
        };
        match MeetingRecorder::start(&self.shared.meeting_dir(id), &self.shared.keys.audio) {
            Ok(recorder) => {
                let mut lines = vec!["Das Meeting wird aufgenommen.".to_string()];
                lines.extend(recorder.warnings.iter().cloned());
                shell::send(Command::Notify(lines.join("\n")));
                self.meeting_recorder = Some(recorder);
                {
                    let mut ui = self.shared.ui_state();
                    ui.recording_id = Some(id);
                    ui.recording_since = Some(Instant::now());
                    ui.select = Some(id);
                }
                shell::send(Command::MeetingMenu {
                    recording: true,
                    muted: false,
                    teams_muted: false,
                });
                // Started from the tray menu while the question was up, it has nothing left to ask.
                shell::send(Command::EndOffer(OfferEnd::Withdrawn));
                self.meeting_number += 1;
                self.watch_teams();
                shell::send(Command::ShowBadge);
                shell::send(Command::Tooltip(
                    "Lokalschrift: nimmt ein Meeting auf".to_string(),
                ));
                self.update_icon();
            }
            Err(error) => {
                crate::log::warn("could not start the meeting recording");
                let _ = self.shared.store().delete_meeting(id);
                let _ = std::fs::remove_dir_all(self.shared.meeting_dir(id));
                shell::send(Command::Notify(format!(
                    "Die Aufnahme konnte nicht gestartet werden: {error}"
                )));
            }
        }
        self.shared.touch();
    }

    fn close_recording(&mut self) -> Option<(i64, Vec<String>)> {
        let recorder = self.meeting_recorder.take()?;
        self.teams_watch.store(0, Ordering::Relaxed);
        self.teams_reading = None;
        let problems = recorder.stop();
        let id = {
            let mut ui = self.shared.ui_state();
            ui.recording_since = None;
            ui.muted = false;
            ui.teams_muted = false;
            ui.recording_id.take()
        }?;
        let store = self.shared.store();
        // A track that couldn't be finished has no end marker. What did reach the disk still counts.
        if problems.is_empty() {
            let _ = store.mark_audio_sealed(id);
        }
        let _ = store.set_meeting_state(id, "queued", None);
        Some((id, problems))
    }

    fn on_teams_meeting(&mut self, event: WatchEvent) {
        match event {
            WatchEvent::Started => {
                crate::log::info("a Teams meeting started");
                let offer = self
                    .teams_offer
                    .meeting_started(self.meeting_recorder.is_some());
                if offer && offers_recording(&self.shared.store()) {
                    shell::send(Command::OfferRecording);
                }
            }
            WatchEvent::Ended => {
                crate::log::info("a Teams meeting ended");
                shell::send(Command::EndOffer(OfferEnd::Withdrawn));
                if self.teams_offer.meeting_ended() {
                    // First, because a later notification replaces it, and a warning about the
                    // recording from stopping it matters more.
                    shell::send(Command::Notify(
                        "Das Teams-Meeting ist beendet, deshalb wurde die Aufnahme gestoppt. Das Transkript wird erstellt."
                            .to_string(),
                    ));
                    self.stop_meeting();
                }
            }
        }
    }

    fn accept_offer(&mut self) {
        let accepted = self.teams_offer.accepted(self.meeting_recorder.is_some());
        // First, so the recording that starts doesn't count as having withdrawn it. An answer that
        // came too late, after the meeting or with a recording already running, is logged as such.
        shell::send(Command::EndOffer(if accepted {
            OfferEnd::Accepted
        } else {
            OfferEnd::Withdrawn
        }));
        if accepted {
            self.start_meeting();
            if self.meeting_recorder.is_some() {
                self.teams_offer.recording_started_from_offer();
            }
        }
    }

    fn stop_meeting(&mut self) {
        self.teams_offer.recording_stopped();
        let Some((id, problems)) = self.close_recording() else {
            return;
        };
        for problem in problems {
            shell::send(Command::Notify(problem));
        }
        shell::send(Command::HideBadge);
        shell::send(Command::MeetingMenu {
            recording: false,
            muted: false,
            teams_muted: false,
        });
        shell::send(Command::Tooltip(format!(
            "Lokalschrift: bereit, läuft auf {}",
            self.device
        )));
        self.update_icon();
        self.queue_meeting(id);
        self.shared.touch();
    }

    /// Leave the microphone out of the running recording, or take it back in. Each recording starts
    /// with the microphone on.
    fn toggle_mute(&mut self) {
        if self.meeting_recorder.is_none() {
            return;
        }
        let muted = {
            let mut ui = self.shared.ui_state();
            ui.muted = !ui.muted;
            ui.muted
        };
        crate::log::info(if muted {
            "the meeting microphone was muted"
        } else {
            "the meeting microphone was unmuted"
        });
        self.apply_mute();
    }

    /// Mute the microphone track if you muted it here, or if you're muted in Teams and that's
    /// followed. A reading of Teams that isn't there never mutes.
    fn apply_mute(&mut self) {
        let Some(recorder) = &self.meeting_recorder else {
            return;
        };
        let follows = self.teams_watch.load(Ordering::Relaxed) != 0;
        let (muted, teams_muted) = {
            let mut ui = self.shared.ui_state();
            ui.teams_muted = follows && self.teams_reading == Some(true);
            (ui.muted, ui.teams_muted)
        };
        recorder.set_muted(muted || teams_muted);
        shell::send(Command::MeetingMenu {
            recording: true,
            muted,
            teams_muted,
        });
        self.shared.request_repaint();
    }

    /// Have the watcher look for the running recording if Teams' mute is followed, and forget what
    /// it said before, as that was for another recording or setting.
    fn watch_teams(&mut self) {
        let number = if follows_teams_mute(&self.shared.store()) {
            self.meeting_number
        } else {
            0
        };
        self.teams_watch.store(number, Ordering::Relaxed);
        self.teams_reading = None;
    }

    fn summary_source(&self, id: i64) -> Vec<String> {
        let store = self.shared.store();
        transcript_lines(
            &store.utterances(id).unwrap_or_default(),
            &store.speaker_names(id).unwrap_or_default(),
        )
    }

    fn quit(&mut self) -> ! {
        // Leaves the meeting queued, so the next start transcribes it.
        self.close_recording();
        shell::send(Command::Remove);
        std::thread::sleep(std::time::Duration::from_millis(150));
        std::process::exit(0);
    }

    fn handle(&mut self, event: Event) {
        match event {
            Event::Hotkey(HotkeyEvent::Pressed) => self.start_recording(),
            Event::Hotkey(HotkeyEvent::Released) => self.stop_recording(Some(focused_window())),
            Event::Hotkey(HotkeyEvent::Confirmed) => self.accept_offer(),
            Event::Hotkey(HotkeyEvent::Cancelled) => {
                self.finish_recording();
                self.settle();
            }
            Event::Menu(MenuChoice::Open) => open_window(&self.shared),
            Event::Menu(MenuChoice::ToggleMeeting) | Event::ToggleMeeting => {
                if self.meeting_recorder.is_none() {
                    self.start_meeting();
                } else {
                    self.stop_meeting();
                }
            }
            Event::Menu(MenuChoice::ToggleMute) | Event::ToggleMute => self.toggle_mute(),
            Event::TeamsMute(number, reading) => {
                // A reading for a recording that has ended, or from before the setting changed.
                let watching = self.teams_watch.load(Ordering::Relaxed);
                if number != 0 && number == watching {
                    self.teams_reading = reading;
                    self.apply_mute();
                }
            }
            Event::RestartToRestore => {
                if self.meeting_recorder.is_some() {
                    shell::send(Command::Notify(
                        "Während einer Meeting-Aufnahme startet Lokalschrift nicht neu. Beende sie zuerst."
                            .to_string(),
                    ));
                    return;
                }
                match crate::backup::restart() {
                    Ok(()) => self.quit(),
                    Err(error) => shell::send(Command::Notify(format!(
                        "Lokalschrift konnte nicht neu starten. Beende es und starte es selbst, dann wird die Sicherung eingesetzt. ({error})"
                    ))),
                }
            }
            Event::FollowTeamsMuteChanged => {
                if self.meeting_recorder.is_some() {
                    self.watch_teams();
                }
                self.apply_mute();
            }
            Event::TeamsMeeting(event) => self.on_teams_meeting(event),
            Event::Menu(MenuChoice::Quit) => self.quit(),
            Event::Loaded(device) => {
                self.ready = true;
                self.device = device.clone();
                let label = if device == "NPU" {
                    "NPU (Intel AI Boost)".to_string()
                } else {
                    device
                };
                if self.meeting_recorder.is_none() {
                    shell::send(Command::Tooltip(format!(
                        "Lokalschrift: bereit, läuft auf {label}"
                    )));
                }
                {
                    let mut ui = self.shared.ui_state();
                    ui.device = label;
                    ui.uses_npu = self.device == "NPU";
                }
                self.update_icon();
                self.settle();
                self.shared.request_repaint();
            }
            Event::LoadProgress(status) => {
                shell::send(Command::Tooltip(format!("Lokalschrift: {status}")))
            }
            Event::LoadFailed(message) => {
                self.load_failed = true;
                self.pending = 0;
                self.paste_targets.clear();
                self.shared.ui_state().device = "Laden fehlgeschlagen".to_string();
                shell::send(Command::Tooltip(
                    "Lokalschrift: die Spracherkennung konnte nicht geladen werden".to_string(),
                ));
                shell::send(Command::Notify(format!(
                    "Die Spracherkennung konnte nicht geladen werden: {message}"
                )));
                self.message("Modell konnte nicht geladen werden", Color::Accent, 4000);
                self.shared.request_repaint();
            }
            Event::Transcribed {
                text,
                audio_seconds,
                process_seconds,
                device,
            } => {
                self.on_transcribed(text, audio_seconds, process_seconds, device);
            }
            Event::Polished {
                dictation,
                rewritten,
            } => {
                self.pending = self.pending.saturating_sub(1);
                self.rewriting = self.rewriting.saturating_sub(1);
                self.deliver(dictation, rewritten, true);
            }
            Event::PolishChanged => {
                let _ = self.llm.send(LlmJob::Settle);
            }
            Event::TranscribeFailed(message) => {
                self.paste_targets.pop_front();
                self.pending = self.pending.saturating_sub(1);
                shell::send(Command::Notify(format!(
                    "Transkription fehlgeschlagen: {message}"
                )));
                if !self.recording {
                    self.message("Transkription fehlgeschlagen", Color::Accent, 3000);
                }
            }
            Event::MeetingProgress(id, message) => {
                self.shared.ui_state().progress.insert(id, message);
                self.shared.request_repaint();
            }
            Event::MeetingDone {
                id,
                utterances,
                voices,
                model,
            } => {
                let title = self
                    .shared
                    .store()
                    .meeting(id)
                    .ok()
                    .flatten()
                    .map(|m| m.title);
                let Some(title) = title else {
                    // Deleted while it was being processed.
                    let _ = std::fs::remove_dir_all(self.shared.meeting_dir(id));
                    return;
                };
                let directory = self.shared.meeting_dir(id);
                let saved = store_transcript(&mut self.shared.store(), &directory, id, utterances);
                self.shared.ui_state().progress.remove(&id);
                // Checked again here, in case this was turned off while the meeting was processed.
                if saved.is_ok() && !voices.is_empty() && recognizes_voices(&self.shared.store()) {
                    let kept = self.shared.store().set_meeting_voices(id, model, &voices);
                    if kept.is_err() {
                        crate::log::warn("couldn't save a meeting's voice prints");
                    }
                }
                if let Err(error) = saved {
                    crate::log::error(&format!("couldn't save meeting {id}: {error}"));
                    let message = "Das Transkript konnte nicht gespeichert werden. Das Audio wurde behalten, du kannst es also erneut versuchen.";
                    let _ = self
                        .shared
                        .store()
                        .set_meeting_state(id, "failed", Some(message));
                    shell::send(Command::Notify(message.to_string()));
                    self.shared.touch();
                    return;
                }
                shell::send(Command::Notify(format!(
                    "Das Transkript von \u{201e}{title}\u{201c} ist fertig."
                )));
                self.shared.touch();
            }
            Event::MeetingFailed(id, message) => {
                self.shared.ui_state().progress.remove(&id);
                let exists = matches!(self.shared.store().meeting(id), Ok(Some(_)));
                if !exists {
                    let _ = std::fs::remove_dir_all(self.shared.meeting_dir(id));
                    return;
                }
                let _ = self
                    .shared
                    .store()
                    .set_meeting_state(id, "failed", Some(&message));
                shell::send(Command::Notify(format!(
                    "Das Meeting konnte nicht verarbeitet werden: {message}"
                )));
                self.shared.touch();
            }
            Event::SummaryProgress(id, message) => {
                self.shared.ui_state().summary_progress.insert(id, message);
                self.shared.request_repaint();
            }
            Event::SummaryDone(id, text) => {
                let source = self.summary_sources.remove(&id);
                if matches!(self.shared.store().meeting(id), Ok(Some(_))) {
                    let outdated = source.as_ref() != Some(&self.summary_source(id));
                    let _ = self.shared.store().set_summary(id, &text, outdated);
                }
                let mut ui = self.shared.ui_state();
                ui.summarizing.remove(&id);
                ui.summary_progress.remove(&id);
                drop(ui);
                self.shared.touch();
            }
            Event::SummaryFailed(id, reason) => {
                self.summary_sources.remove(&id);
                shell::send(Command::Notify(format!(
                    "Das Meeting konnte nicht zusammengefasst werden: {reason}"
                )));
                let mut ui = self.shared.ui_state();
                ui.summarizing.remove(&id);
                ui.summary_progress.remove(&id);
                ui.summary_notes.insert(
                    id,
                    format!("Die Zusammenfassung ist fehlgeschlagen: {reason}"),
                );
                drop(ui);
                self.shared.touch();
            }
            Event::Import(path) => {
                let people = self.shared.ui_state().people;
                let title = Path::new(&path)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let created =
                    self.shared
                        .store()
                        .create_meeting(&title, "queued", Some(&path), people);
                if let Ok(id) = created {
                    self.shared.ui_state().select = Some(id);
                    self.queue_meeting(id);
                    self.shared.touch();
                }
            }
            Event::Retry(id) => {
                let people = self.shared.ui_state().people;
                if self.shared.store().queue_again(id, people).is_ok() {
                    self.queue_meeting(id);
                    self.shared.touch();
                }
            }
            Event::Delete(id) => {
                let _ = self.shared.store().delete_meeting(id);
                let _ = std::fs::remove_dir_all(self.shared.meeting_dir(id));
                self.shared.touch();
            }
            Event::Summarize(id) => {
                let lines = self.summary_source(id);
                self.summary_sources.insert(id, lines.clone());
                {
                    let mut ui = self.shared.ui_state();
                    ui.summarizing.insert(id);
                    ui.summary_notes.remove(&id);
                    ui.summary_progress.remove(&id);
                }
                let _ = self.llm.send(LlmJob::Summarize(id, lines));
                self.shared.touch();
            }
            Event::SetTalkMode(mode) => {
                // Changing how the key works mid-recording would leave nothing able to stop it.
                self.finish_recording();
                self.settle();
                if set_talk_mode(&self.shared.store(), mode).is_err() {
                    shell::send(Command::Notify(
                        "Diese Auswahl konnte nicht gespeichert werden, beim nächsten Start gilt wieder die alte Sprechtaste."
                            .to_string(),
                    ));
                }
                hotkey::set_mode(mode);
            }
            Event::RecordingLimit(number) => {
                if self.recording && number == self.recording_number {
                    hotkey::recording_ended();
                    // Nobody may be there, so what was said doesn't go into whatever is in front.
                    self.stop_recording(None);
                    shell::send(Command::Notify(
                        "Das Diktat wurde nach 10 Minuten beendet, damit das Mikrofon nicht offen bleibt. Der Text steht im Verlauf."
                            .to_string(),
                    ));
                }
            }
            Event::SetHotkey(name) => {
                self.finish_recording();
                self.settle();
                let _ = settings::set_hotkey(&self.shared.store(), &name);
                hotkey::set_key(&name);
            }
            Event::SpeechModelChanged => {
                crate::log::info("speech model changed");
                let _ = self.speech.send(SpeechJob::Reload);
            }
        }
    }
}

/// Start everything except the window. Returns once the background threads are running.
pub fn start(
    data_dir: PathBuf,
    runtime_dir: PathBuf,
    keys: Keys,
    forced_device: Option<String>,
) -> Result<Arc<Shared>> {
    let meetings_dir = data_dir.join("meetings");
    let models_dir = data_dir.join("models");
    let store = Store::open(&data_dir.join(DATABASE_FILE), &keys.database)?;
    encrypt_existing_audio(&meetings_dir, &keys.audio)?;
    let hotkey_name = settings::hotkey(&store)?;
    let talk_mode_at_start = talk_mode(&store);
    let (events, incoming) = mpsc::channel::<Event>();
    let shared = Arc::new(Shared {
        store: Mutex::new(store),
        data_dir: data_dir.clone(),
        meetings_dir,
        models_dir: models_dir.clone(),
        runtime_dir,
        keys,
        ui: Mutex::new(UiState {
            device: "Wird geladen…".to_string(),
            ..UiState::default()
        }),
        generation: AtomicU64::new(0),
        repaint: Mutex::new(None),
        events: events.clone(),
        window: AtomicIsize::new(0),
        polish_ready: AtomicBool::new(false),
        locked: AtomicBool::new(true),
        verifying: AtomicBool::new(false),
    });

    let recorder = Recorder::new();
    let (choices, choice_events) = mpsc::channel::<MenuChoice>();
    shell::start(
        recorder.level.clone(),
        "Lokalschrift: Spracherkennung wird geladen…",
        choices,
    );
    let forward = events.clone();
    let shared_for_tray = Arc::clone(&shared);
    std::thread::spawn(move || {
        while let Ok(choice) = choice_events.recv() {
            match choice {
                MenuChoice::Open => open_window(&shared_for_tray),
                other => {
                    let _ = forward.send(Event::Menu(other));
                }
            }
        }
    });
    let (keys_tx, keys_rx) = mpsc::channel::<HotkeyEvent>();
    hotkey::start(&hotkey_name, talk_mode_at_start, keys_tx);
    let forward = events.clone();
    std::thread::spawn(move || {
        while let Ok(event) = keys_rx.recv() {
            let _ = forward.send(Event::Hotkey(event));
        }
    });
    if !manifest::SPEECH.is_present(&models_dir) {
        shell::send(Command::Notify(
            "Die Spracherkennung wird eingerichtet. Beim ersten Start werden etwa 3 GB heruntergeladen, das kann einige Minuten dauern.".to_string(),
        ));
    }

    let forward = events.clone();
    detect::start(move |event| {
        let _ = forward.send(Event::TeamsMeeting(event));
    });
    let forward = events.clone();
    let teams_watch = teams_mute::start(move |number, reading| {
        let _ = forward.send(Event::TeamsMute(number, reading));
    });

    let (speech_tx, speech_rx) = mpsc::channel();
    let thread_shared = Arc::clone(&shared);
    std::thread::Builder::new()
        .name("speech".into())
        .spawn(move || speech_thread(thread_shared, speech_rx, forced_device))?;
    let (meeting_tx, meeting_rx) = mpsc::channel();
    let thread_shared = Arc::clone(&shared);
    let meeting_speech = speech_tx.clone();
    std::thread::Builder::new()
        .name("meetings".into())
        .spawn(move || meeting_thread(thread_shared, meeting_rx, meeting_speech))?;
    let (llm_tx, llm_rx) = mpsc::channel();
    let _ = llm_tx.send(LlmJob::Settle);
    let thread_shared = Arc::clone(&shared);
    std::thread::Builder::new()
        .name("summaries".into())
        .spawn(move || llm_thread(thread_shared, llm_rx))?;

    let mut controller = Controller {
        shared: Arc::clone(&shared),
        recorder,
        speech: speech_tx,
        meetings: meeting_tx,
        llm: llm_tx,
        recording_number: 0,
        paste_targets: VecDeque::new(),
        rewriting: 0,
        meeting_recorder: None,
        teams_offer: TeamsOffer::default(),
        teams_watch,
        meeting_number: 0,
        teams_reading: None,
        recording: false,
        ready: false,
        load_failed: false,
        pending: 0,
        started_at: Instant::now(),
        device: "Wird geladen…".to_string(),
        summary_sources: HashMap::new(),
    };
    // The indicators are protected until the setting says otherwise.
    shell::send(Command::Protect(settings::protects_window(
        &controller.shared.store(),
    )));
    // Anything a crash or quit cut short: whatever reached the disk still gets transcribed.
    let unfinished = controller.shared.store().unfinished_meetings()?;
    for meeting in unfinished {
        controller
            .shared
            .store()
            .set_meeting_state(meeting.id, "queued", None)?;
        controller.queue_meeting(meeting.id);
    }
    std::thread::Builder::new()
        .name("controller".into())
        .spawn(move || {
            while let Ok(event) = incoming.recv() {
                // The panic hook logs it. The next event must still be handled.
                let _ = catch_unwind(AssertUnwindSafe(|| controller.handle(event)));
            }
        })?;
    Ok(shared)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::temp_dir;

    fn said() -> Vec<Utterance> {
        vec![Utterance {
            start: 0.0,
            end: 1.0,
            speaker: "1".to_string(),
            text: "ki wi".to_string(),
        }]
    }

    fn meeting(dir: &Path) -> (Store, PathBuf, i64) {
        let store = Store::open(&dir.join(DATABASE_FILE), &[1; 32]).unwrap();
        let id = store.create_meeting("t", "queued", None, None).unwrap();
        let audio = dir.join(id.to_string());
        std::fs::create_dir_all(&audio).unwrap();
        std::fs::write(audio.join("system.enc"), b"x").unwrap();
        (store, audio, id)
    }

    #[test]
    fn a_meeting_gets_an_offer_unless_something_is_recording() {
        assert!(TeamsOffer::default().meeting_started(false));
        assert!(!TeamsOffer::default().meeting_started(true));
    }

    #[test]
    fn an_offer_is_only_good_during_the_meeting_and_with_nothing_recording() {
        let mut offer = TeamsOffer::default();
        assert!(!offer.accepted(false));
        offer.meeting_started(false);
        assert!(offer.accepted(false));
        assert!(!offer.accepted(true));
        offer.meeting_ended();
        assert!(!offer.accepted(false));
    }

    #[test]
    fn only_a_recording_from_the_offer_stops_with_the_meeting() {
        let mut offer = TeamsOffer::default();
        offer.meeting_started(false);
        assert!(!offer.meeting_ended(), "started by hand");

        offer.meeting_started(false);
        offer.recording_started_from_offer();
        assert!(offer.meeting_ended());

        // Stopped by hand, then started again by hand during the same meeting.
        offer.meeting_started(false);
        offer.recording_started_from_offer();
        offer.recording_stopped();
        assert!(!offer.meeting_ended());
    }

    #[test]
    fn late_text_only_goes_where_it_was_spoken() {
        assert!(may_paste_late(Some(7), 7));
        assert!(!may_paste_late(Some(7), 8));
        assert!(!may_paste_late(None, 7));
    }

    #[test]
    fn a_panicking_job_becomes_an_error() {
        let result: Result<()> = guarded(|| panic!("boom"));
        assert!(result.is_err());
        assert_eq!(guarded(|| Ok(5)).unwrap(), 5);
    }

    #[test]
    fn a_saved_transcript_removes_its_audio() {
        let dir = temp_dir();
        let (mut store, audio, id) = meeting(&dir);
        store.set_word("ki wi", "Kiwi").unwrap();
        store_transcript(&mut store, &audio, id, said()).unwrap();
        assert!(!audio.exists());
        assert_eq!(store.utterances(id).unwrap()[0].text, "Kiwi");
    }

    #[test]
    fn kept_audio_stays_after_saving() {
        let dir = temp_dir();
        let (mut store, audio, id) = meeting(&dir);
        settings::set_keeps_meeting_audio(&store, true).unwrap();
        store_transcript(&mut store, &audio, id, said()).unwrap();
        assert!(audio.exists());
    }

    #[test]
    fn a_transcript_that_cant_be_saved_keeps_its_audio() {
        let dir = temp_dir();
        let (mut store, audio, id) = meeting(&dir);
        store.drop_utterances_for_test();
        assert!(store_transcript(&mut store, &audio, id, said()).is_err());
        assert!(audio.join("system.enc").exists());
    }
}
