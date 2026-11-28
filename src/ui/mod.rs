//! The main window: history, meetings, dictionary and settings. Text from transcripts and summaries
//! is only ever shown as plain text, so it can't add links or images.

use crate::app::{Event, Shared};
use crate::hotkey::{DEFAULT_HOTKEY, HOTKEYS, TalkMode, hotkey_label};
use crate::import::EXTENSIONS;
use crate::insert::AfterPaste;
use crate::insert::copy_private;
use crate::llm_server::ServerSettings;
use crate::meetings::{
    ME, MIN_SECONDS_TO_RECOGNIZE, UNASSIGNED, Utterance, format_markdown, format_time,
    safe_file_name, speaker_label, words_of,
};
use crate::models::{
    SPEAKER_MODELS, SPEECH_MODELS, speaker_model as find_speaker_model,
    speech_model as find_speech_model,
};
use crate::playback::Player;
use crate::settings::{
    self, SummaryEngine, after_paste, choose_speaker_model, choose_speech_model,
    chosen_speaker_model, chosen_speech_model, offers_recording, polishes_dictation,
    protects_window, recognizes_voices, server_settings, set_after_paste, set_offers_recording,
    set_polishes_dictation, set_protects_window, set_recognizes_voices, set_server_settings,
    set_summary_engine, summary_engine, talk_mode,
};
use crate::store::{
    HistoryEntry, KnownVoice, Meeting, NameWithoutVoice, NoSuggestion, Remembered, Task,
    VoiceSuggestion,
};
use crate::summary::{Block, Span, summary_blocks};
use crate::tasks::{
    TaskFilter, TaskGroup, group_by_meeting, people_on_tasks, tasks_as_text, visible_tasks,
};
use fields::{FieldId, FieldLook, Fields, field};
use gpui::{
    AnyElement, AppContext, ClickEvent, Context, Entity, InteractiveElement, IntoElement,
    MouseButton, MouseDownEvent, ParentElement, Pixels, Point, Render, StatefulInteractiveElement,
    Styled, Window, anchored, deferred, div, prelude::FluentBuilder, px, svg,
};
use gpui_component::input::InputState;
use gpui_component::scroll::ScrollableElement;
use look::{
    GROUP_GAP, ITEM_GAP, LINE_GAP, PAGE_MARGIN, Tagged, Tokens, button, checkbox, column,
    control_key, heading, hint, link, row, selectable, separator, small_button, strong, text,
    vertical_separator, web_link, wrapping_row,
};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    IsIconic, SW_HIDE, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow,
};

mod backup_page;
mod fields;
mod look;
mod meetings_page;
#[cfg(test)]
mod screenshots;
mod settings_page;
mod tasks_page;
#[cfg(test)]
mod tests;

use settings_page::{SettingsSection, language_model_size};

const WINDOW_TITLE: &str = "Lokalschrift";
const WINDOW_WIDTH: f32 = 900.0;
const WINDOW_HEIGHT: f32 = 600.0;

/// The main window, if it exists yet.
fn main_window(shared: &Shared) -> Option<isize> {
    Some(shared.window.load(Ordering::SeqCst)).filter(|&window| window != 0)
}

/// Show the window through Windows directly, as this is called from other threads too.
pub fn show_window(shared: &Shared) {
    if let Some(window) = main_window(shared) {
        // Again each time, in case it didn't take earlier, as this is the moment it matters. It stays
        // set from the start, so a busy database is no reason to keep the window waiting.
        let protect = shared
            .try_store()
            .is_some_and(|store| protects_window(&store));
        if protect && let Err(error) = crate::protect::set_protected(window, true) {
            crate::log::warn(&format!("couldn't protect the window: {error}"));
            crate::shell::send(crate::shell::Command::Notify(error.to_string()));
        }
        // SAFETY: `window` is this program's window.
        unsafe {
            // A minimized window is hidden while it's still minimized, and showing it alone would bring
            // it back as only a taskbar button, which the next check hides again.
            let show = if IsIconic(window as _) != 0 {
                SW_RESTORE
            } else {
                SW_SHOW
            };
            ShowWindow(window as _, show);
            SetForegroundWindow(window as _);
        }
    } else {
        // The window shows itself once it exists, if this came first.
        crate::log::warn("the window to show doesn't exist yet");
    }
    shared.touch();
}

/// Hide the window. Whoever opens it next has to confirm who they are again.
fn hide_window(shared: &Shared) {
    shared.locked.store(true, Ordering::SeqCst);
    take_window_off_screen(shared);
}

/// Hide the window if it's minimized, so that it waits in the tray instead of taking two places. It
/// stays unlocked, as it did as a taskbar button. Asked of Windows each time, as the tray can have
/// restored the window from another thread a moment ago, which must not be undone.
fn move_to_tray_if_minimized(shared: &Shared) {
    if let Some(window) = main_window(shared) {
        // SAFETY: `window` is this program's window.
        unsafe {
            if IsIconic(window as _) != 0 {
                ShowWindow(window as _, SW_HIDE);
            }
        }
    }
}

fn take_window_off_screen(shared: &Shared) {
    if let Some(window) = main_window(shared) {
        // SAFETY: `window` is this program's window.
        unsafe { ShowWindow(window as _, SW_HIDE) };
    }
}

fn date(seconds: f64) -> String {
    local_time(seconds)
        .map(|time| time.format("%d.%m.%Y %H:%M").to_string())
        .unwrap_or_default()
}

/// How much time one heading in the history covers.
#[derive(PartialEq, Debug, Clone, Copy)]
enum Period {
    Day,
    Week,
    Month,
}

const WEEKDAYS: [&str; 7] = [
    "Montag",
    "Dienstag",
    "Mittwoch",
    "Donnerstag",
    "Freitag",
    "Samstag",
    "Sonntag",
];
const WEEKDAYS_SHORT: [&str; 7] = ["Mo.", "Di.", "Mi.", "Do.", "Fr.", "Sa.", "So."];
const MONTHS: [&str; 12] = [
    "Januar",
    "Februar",
    "März",
    "April",
    "Mai",
    "Juni",
    "Juli",
    "August",
    "September",
    "Oktober",
    "November",
    "Dezember",
];

fn week_start(day: chrono::NaiveDate) -> chrono::NaiveDate {
    use chrono::Datelike;
    day - chrono::Days::new(u64::from(day.weekday().num_days_from_monday()))
}

/// The heading a history entry from `day` goes under, seen from `today`: single days for this
/// week, whole weeks for the four before it, then months.
fn history_group(day: chrono::NaiveDate, today: chrono::NaiveDate) -> (String, Period) {
    use chrono::Datelike;
    if day >= today {
        return ("Heute".to_string(), Period::Day);
    }
    if today.pred_opt() == Some(day) {
        return ("Gestern".to_string(), Period::Day);
    }
    let this_week = week_start(today);
    if day >= this_week {
        let name = WEEKDAYS[day.weekday().num_days_from_monday() as usize];
        return (name.to_string(), Period::Day);
    }
    match (this_week - week_start(day)).num_days() / 7 {
        1 => ("Letzte Woche".to_string(), Period::Week),
        2..=4 => (
            format!("Woche vom {}", week_start(day).format("%d.%m.")),
            Period::Week,
        ),
        _ => (
            format!("{} {}", MONTHS[day.month0() as usize], day.year()),
            Period::Month,
        ),
    }
}

fn local_time(seconds: f64) -> Option<chrono::DateTime<chrono::Local>> {
    chrono::DateTime::from_timestamp(seconds as i64, 0).map(|utc| utc.with_timezone(&chrono::Local))
}

/// When an entry was made, leaving out what its heading already says.
fn entry_time(time: chrono::NaiveDateTime, period: Period) -> String {
    use chrono::Datelike;
    match period {
        Period::Day => time.format("%H:%M").to_string(),
        Period::Week | Period::Month => format!(
            "{} {}",
            WEEKDAYS_SHORT[time.weekday().num_days_from_monday() as usize],
            time.format("%d.%m. %H:%M")
        ),
    }
}

#[derive(PartialEq, Clone, Copy, Debug)]
enum Tab {
    History,
    Meetings,
    Tasks,
    Dictionary,
    Settings,
}

#[derive(PartialEq, Clone, Copy, Debug)]
enum MeetingView {
    Transcript,
    Summary,
}

#[derive(Default)]
struct MeetingDetail {
    meeting: Option<Meeting>,
    utterances: Vec<Utterance>,
    names: HashMap<String, String>,
    summary: Option<(String, bool)>,
    has_audio: bool,
    suggestions: Vec<VoiceSuggestion>,
    no_suggestion: Option<NoSuggestion>,
}

/// A task as it's being typed.
#[derive(Default)]
struct TaskDraft {
    who: String,
    what: String,
    due: String,
}

/// A word being corrected in the transcript.
struct Correction {
    part: usize,
    word: String,
    replacement: String,
    add_to_dictionary: bool,
}

enum Confirm {
    Download(i64),
    UseClaude,
    DownloadForRewriting,
    RecognizeVoices,
    DeleteVoice(i64, String),
    DeleteTask(i64, String),
    Delete(i64, String),
}

/// The drop-down lists in the window, of which one at a time can be open.
#[derive(PartialEq, Clone, Copy, Debug)]
enum Menu {
    People,
    Speaker,
    TaskPerson,
    SpeechModel,
    Hotkey,
    TalkMode,
    AfterPaste,
    SummaryEngine,
    SpeakerModel,
}

/// A click handler for a control, which redraws the window afterwards.
type Act = Box<dyn Fn(&ClickEvent, &mut Window, &mut gpui::App)>;

pub struct MainWindow {
    shared: Arc<Shared>,
    tab: Tab,
    seen_generation: u64,
    history_search: String,
    history: Vec<HistoryEntry>,
    selected_entry: Option<i64>,
    /// History headings folded open or shut by hand, by their label and whether a search was on.
    folds: HashMap<(String, bool), bool>,
    phrase: String,
    replacement: String,
    words: Vec<(String, String)>,
    selected_word: Option<String>,
    meeting_search: String,
    meetings: Vec<Meeting>,
    selected_meeting: Option<i64>,
    detail: MeetingDetail,
    title: String,
    view: MeetingView,
    speaker: Option<String>,
    speaker_name: String,
    hotkey: String,
    keep_audio: bool,
    /// Meetings written in whole stretches and then given to speakers, with Whisper.
    phrases_first: bool,
    offer_recording: bool,
    follow_teams_mute: bool,
    speaker_model: &'static str,
    speech_model: &'static str,
    engine: SummaryEngine,
    server: ServerSettings,
    polish: bool,
    protect: bool,
    talk: TalkMode,
    clipboard: AfterPaste,
    recognize: bool,
    known_voices: Vec<KnownVoice>,
    names_without_voice: Vec<NameWithoutVoice>,
    /// What became of the voice of the speaker last named in this meeting.
    voice_note: Option<String>,
    backup: backup_page::BackupForm,
    settings_section: SettingsSection,
    /// Which models were here when last looked, and for which generation, speaker model and device.
    models_here: Option<(settings_page::ModelsKey, Vec<crate::app::ModelPack>)>,
    tasks: Vec<Task>,
    task_filter: TaskFilter,
    new_task: TaskDraft,
    editing_task: Option<(i64, TaskDraft)>,
    #[cfg(test)]
    copied: Option<String>,
    starts_with_windows: bool,
    player: Player,
    /// Which part of the transcript was last started.
    playing: Option<usize>,
    /// Whether anything has been decrypted for playing since it was last dropped.
    audio_in_memory: bool,
    correcting: Option<Correction>,
    confirm: Option<Confirm>,
    problem: Option<String>,
    stale: bool,
    /// The drop-down list that's open.
    open_menu: Option<Menu>,
    /// A part of the transcript right-clicked, and where.
    context_menu: Option<(usize, Point<Pixels>)>,
    inputs: HashMap<FieldId, Entity<InputState>>,
    /// The theme the window was last drawn in, to follow Windows when it changes.
    dark: Option<bool>,
    /// A theme to draw in whatever Windows says, for pictures of both.
    theme: Option<bool>,
}

impl MainWindow {
    pub fn new(shared: Arc<Shared>) -> Self {
        let (talk_mode_now, clipboard_now, recognize_now) = {
            let store = shared.store();
            (
                talk_mode(&store),
                after_paste(&store),
                recognizes_voices(&store),
            )
        };
        let speech_model = chosen_speech_model(&shared.store()).key;
        let follow_teams_mute = settings::follows_teams_mute(&shared.store());
        let phrases_first = settings::writes_phrases_first(&shared.store());
        let (hotkey, keep_audio, offer_recording, speaker_model, engine, server, polish, protect) = {
            let store = shared.store();
            (
                settings::hotkey(&store).unwrap_or_else(|_| DEFAULT_HOTKEY.to_string()),
                settings::keeps_meeting_audio(&store).unwrap_or(false),
                offers_recording(&store),
                chosen_speaker_model(&store).key,
                summary_engine(&store),
                server_settings(&store),
                polishes_dictation(&store),
                protects_window(&store),
            )
        };
        MainWindow {
            shared,
            tab: Tab::History,
            seen_generation: u64::MAX,
            history_search: String::new(),
            history: Vec::new(),
            selected_entry: None,
            folds: HashMap::new(),
            phrase: String::new(),
            replacement: String::new(),
            words: Vec::new(),
            selected_word: None,
            meeting_search: String::new(),
            meetings: Vec::new(),
            selected_meeting: None,
            detail: MeetingDetail::default(),
            title: String::new(),
            view: MeetingView::Transcript,
            speaker: None,
            speaker_name: String::new(),
            hotkey,
            keep_audio,
            phrases_first,
            offer_recording,
            follow_teams_mute,
            speaker_model,
            speech_model,
            engine,
            server,
            polish,
            protect,
            talk: talk_mode_now,
            clipboard: clipboard_now,
            recognize: recognize_now,
            known_voices: Vec::new(),
            names_without_voice: Vec::new(),
            voice_note: None,
            backup: backup_page::BackupForm::default(),
            settings_section: SettingsSection::Dictation,
            models_here: None,
            tasks: Vec::new(),
            task_filter: TaskFilter::default(),
            new_task: TaskDraft::default(),
            editing_task: None,
            #[cfg(test)]
            copied: None,
            starts_with_windows: crate::autostart::is_enabled(),
            player: Player::new(),
            playing: None,
            audio_in_memory: false,
            correcting: None,
            confirm: None,
            problem: None,
            stale: true,
            open_menu: None,
            context_menu: None,
            inputs: HashMap::new(),
            dark: None,
            theme: None,
        }
    }

    fn send(&self, event: Event) {
        let _ = self.shared.events.send(event);
    }

    /// A click handler that changes this window and draws it again.
    fn act(
        &self,
        cx: &mut Context<Self>,
        f: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static {
        cx.listener(move |this, _: &ClickEvent, window, cx| {
            f(this, window, cx);
            cx.notify();
        })
    }

    /// Clear what's held for showing, so that none of it stays in memory longer than it's on screen,
    /// and the next time starts by reading it again.
    fn forget_what_was_shown(&mut self) {
        self.playing = None;
        if std::mem::take(&mut self.audio_in_memory) {
            self.player.forget();
        }
        self.correcting = None;
        self.history.clear();
        self.meetings.clear();
        self.words.clear();
        self.known_voices.clear();
        self.names_without_voice.clear();
        self.voice_note = None;
        self.tasks.clear();
        self.new_task = TaskDraft::default();
        self.editing_task = None;
        self.task_filter = TaskFilter::default();
        // A question on its way can hold a title or a task's text.
        self.confirm = None;
        self.open_menu = None;
        self.context_menu = None;
        self.detail = MeetingDetail::default();
        self.selected_entry = None;
        self.title.clear();
        self.stale = true;
    }

    /// Reload from the database only when something changed, not every time the window is drawn.
    fn reload(&mut self) {
        let generation = self.shared.generation.load(Ordering::Relaxed);
        if let Some(select) = self.shared.ui_state().select.take() {
            self.selected_meeting = Some(select);
            self.tab = Tab::Meetings;
            self.stale = true;
        }
        if generation == self.seen_generation && !self.stale {
            return;
        }
        // If it's busy, keep showing what's there, and read it the next time.
        let Some(store) = self.shared.try_store() else {
            return;
        };
        self.seen_generation = generation;
        self.stale = false;
        // Windows is the record of this, and it can change in Task Manager while Lokalschrift runs.
        self.starts_with_windows = crate::autostart::is_enabled();
        self.history = store.history(&self.history_search, 500).unwrap_or_default();
        self.words = store.dictionary().unwrap_or_default();
        self.known_voices = store.known_voices().unwrap_or_default();
        self.names_without_voice = store.names_without_voice().unwrap_or_default();
        self.tasks = store.tasks().unwrap_or_default();
        self.meetings = store.meetings(&self.meeting_search).unwrap_or_default();
        if self
            .selected_meeting
            .is_some_and(|id| !self.meetings.iter().any(|m| m.id == id))
        {
            self.selected_meeting = None;
        }
        self.detail = match self.selected_meeting {
            Some(id) => MeetingDetail {
                meeting: store.meeting(id).ok().flatten(),
                utterances: store.utterances(id).unwrap_or_default(),
                names: store.speaker_names(id).unwrap_or_default(),
                summary: store.summary(id).ok().flatten(),
                suggestions: if self.recognize {
                    store.voice_suggestions(id).unwrap_or_default()
                } else {
                    Vec::new()
                },
                no_suggestion: store
                    .why_no_suggestion(id, self.recognize)
                    .unwrap_or_default(),
                has_audio: std::fs::read_dir(self.shared.meeting_dir(id))
                    .map(|entries| {
                        entries
                            .flatten()
                            .any(|e| e.path().extension().is_some_and(|x| x == "enc"))
                    })
                    .unwrap_or(false),
            },
            None => MeetingDetail::default(),
        };
        drop(store);
        if let Some(meeting) = &self.detail.meeting {
            self.title = meeting.title.clone();
        }
    }

    /// A drop-down list: a button saying what's chosen, which opens the choices below it.
    #[allow(clippy::too_many_arguments)]
    fn dropdown(
        &self,
        menu: Menu,
        chosen: &str,
        options: Vec<(String, bool)>,
        hover_hint: Option<&'static str>,
        t: &Tokens,
        cx: &mut Context<Self>,
        on_pick: impl Fn(&mut Self, usize) + 'static,
    ) -> AnyElement {
        let key = control_key("combobox", chosen, true);
        let open = self.open_menu == Some(menu);
        let (hover, strong) = (t.button_hover, t.strong);
        let button = div()
            .id(gpui::ElementId::Name(key.clone()))
            .tagged(&key)
            .flex()
            .items_center()
            .gap(px(4.0))
            .h(px(20.0))
            .pl(px(8.0))
            .pr(px(4.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(t.outline)
            .bg(t.button)
            .text_color(t.reading)
            .whitespace_nowrap()
            .cursor_pointer()
            .hover(move |style| style.bg(hover).text_color(strong))
            .child(text(chosen.to_string(), t.reading))
            .child(
                svg()
                    .path("icons/chevron-down.svg")
                    .size(px(12.0))
                    .text_color(t.text),
            )
            .on_click(self.act(cx, move |this, _, _| {
                this.open_menu = if this.open_menu == Some(menu) {
                    None
                } else {
                    Some(menu)
                };
            }))
            .when_some(hover_hint, |this, words| this.tooltip(hint(words)));
        let on_pick = Rc::new(on_pick);
        let list = open.then(|| {
            let choices = options
                .into_iter()
                .enumerate()
                .map(|(index, (label, selected))| {
                    let on_pick = Rc::clone(&on_pick);
                    selectable(
                        &label,
                        selected,
                        t,
                        self.act(cx, move |this, _, _| {
                            this.open_menu = None;
                            on_pick(this, index);
                        }),
                    )
                    .whitespace_nowrap()
                });
            deferred(
                anchored().snap_to_window_with_margin(px(8.0)).child(
                    div()
                        .id("menu")
                        .occlude()
                        .mt(px(2.0))
                        .p(px(4.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .bg(t.panel)
                        .border_1()
                        .border_color(t.line)
                        .rounded(px(6.0))
                        .shadow_md()
                        .max_h(px(360.0))
                        .overflow_y_scroll()
                        .children(choices),
                ),
            )
            .with_priority(1)
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .self_start()
            .child(button)
            .children(list)
            .into_any_element()
    }

    /// A heading that folds what's under it open and shut.
    fn fold(&self, label: &str, open: bool, t: &Tokens, on_toggle: Act) -> AnyElement {
        let key = control_key("button", label, true);
        div()
            .id(gpui::ElementId::Name(key.clone()))
            .tagged(&key)
            .flex()
            .items_center()
            .gap(px(4.0))
            .cursor_pointer()
            .child(
                svg()
                    .path(if open {
                        "icons/chevron-down.svg"
                    } else {
                        "icons/chevron-right.svg"
                    })
                    .size(px(12.0))
                    .text_color(t.text),
            )
            .child(strong(label.to_string(), t))
            .on_click(on_toggle)
            .into_any_element()
    }

    fn history_page(
        &mut self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let search = field(
            self,
            FieldId::HistorySearch,
            FieldLook::new("Transkripte durchsuchen"),
            t,
            window,
            cx,
        );
        let today = chrono::Local::now().date_naive();
        // The same test the store narrows the list by, so whatever it found shows.
        let searching = !self.history_search.is_empty();
        struct Group<'a> {
            label: String,
            period: Period,
            entries: Vec<(String, &'a HistoryEntry)>,
        }
        let history = std::mem::take(&mut self.history);
        let mut groups: Vec<Group> = Vec::new();
        for entry in &history {
            let (label, period, when) = match local_time(entry.created_at).map(|t| t.naive_local())
            {
                Some(time) => {
                    let (label, period) = history_group(time.date(), today);
                    (label, period, entry_time(time, period))
                }
                None => ("Ohne Datum".to_string(), Period::Month, String::new()),
            };
            match groups.last_mut() {
                Some(group) if group.label == label => group.entries.push((when, entry)),
                _ => groups.push(Group {
                    label,
                    period,
                    entries: vec![(when, entry)],
                }),
            }
        }
        let mut list = Vec::new();
        for Group {
            label,
            period,
            entries,
        } in groups
        {
            let fold_key = (label.clone(), searching);
            let open = self
                .folds
                .get(&fold_key)
                .copied()
                .unwrap_or(period == Period::Day || searching);
            list.push(self.fold(
                &label,
                open,
                t,
                Box::new(self.act(cx, move |this, _, _| {
                    this.folds.insert(fold_key.clone(), !open);
                    // Copying or deleting must not reach an entry nobody can see any more.
                    if open {
                        this.selected_entry = None;
                    }
                })),
            ));
            if !open {
                continue;
            }
            for (when, entry) in entries {
                let selected = self.selected_entry == Some(entry.id);
                let mut words = if when.is_empty() {
                    entry.text.clone()
                } else {
                    format!("{when}\n{}", entry.text)
                };
                if let Some(original) = entry.original.as_ref().filter(|_| selected) {
                    words.push_str(&format!("\n\nWie gesprochen: {original}"));
                }
                let id = entry.id;
                list.push(
                    div()
                        .pl(px(16.0))
                        .child(selectable(
                            &words,
                            selected,
                            t,
                            self.act(cx, move |this, _, _| this.selected_entry = Some(id)),
                        ))
                        .into_any_element(),
                );
            }
        }
        let entry = history
            .iter()
            .find(|e| Some(e.id) == self.selected_entry)
            .cloned();
        self.history = history;
        let spoken = entry.as_ref().and_then(|e| e.original.clone());
        let copy = entry.as_ref().map(|e| e.text.clone());
        let delete = entry.as_ref().map(|e| e.id);
        let actions = row()
            .child(button(
                "Kopieren",
                copy.is_some(),
                t,
                self.act(cx, move |this, _, _| {
                    if let Some(text) = &copy
                        && copy_private(text).is_err()
                    {
                        this.problem = Some(
                            "Eine andere App blockiert gerade die Zwischenablage.".to_string(),
                        );
                    }
                }),
            ))
            .when_some(spoken, |row, spoken| {
                row.child(button(
                    "Wie gesprochen kopieren",
                    true,
                    t,
                    self.act(cx, move |this, _, _| {
                        if copy_private(&spoken).is_err() {
                            this.problem = Some(
                                "Eine andere App blockiert gerade die Zwischenablage.".to_string(),
                            );
                        }
                    }),
                ))
            })
            .child(button(
                "Löschen",
                delete.is_some(),
                t,
                self.act(cx, move |this, _, _| {
                    if let Some(id) = delete {
                        let _ = this.shared.store().delete_history(id);
                        this.selected_entry = None;
                        this.stale = true;
                    }
                }),
            ));
        column()
            .size_full()
            .child(search)
            .child(scroll_area("history", list))
            .child(actions)
            .into_any_element()
    }

    fn dictionary_page(
        &mut self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ready = !self.phrase.trim().is_empty() && !self.replacement.trim().is_empty();
        let adding = row()
            .child(field(
                self,
                FieldId::Phrase,
                FieldLook::new("Was es schreibt, z. B. lokal schrift").width(240.0),
                t,
                window,
                cx,
            ))
            .child(field(
                self,
                FieldId::Replacement,
                FieldLook::new("Was du möchtest, z. B. Lokalschrift").width(240.0),
                t,
                window,
                cx,
            ))
            .child(button(
                "Hinzufügen",
                ready,
                t,
                self.act(cx, |this, _, _| {
                    let _ = this
                        .shared
                        .store()
                        .set_word(this.phrase.trim(), this.replacement.trim());
                    this.phrase.clear();
                    this.replacement.clear();
                    this.stale = true;
                }),
            ));
        let words: Vec<AnyElement> = self
            .words
            .iter()
            .map(|(phrase, replacement)| {
                let selected = self.selected_word.as_deref() == Some(phrase.as_str());
                let chosen = phrase.clone();
                selectable(
                    &format!("{phrase} wird zu {replacement}"),
                    selected,
                    t,
                    self.act(cx, move |this, _, _| {
                        this.selected_word = Some(chosen.clone())
                    }),
                )
                .into_any_element()
            })
            .collect();
        column()
            .size_full()
            .child(text(
                "Korrigiert Wörter, die das Modell immer wieder falsch schreibt. Gilt für ganze Wörter und unabhängig von Groß- und Kleinschreibung.",
                t.text,
            ))
            .child(adding)
            .child(separator(t))
            .child(scroll_area("words", words))
            .child(row().child(button(
                "Löschen",
                self.selected_word.is_some(),
                t,
                self.act(cx, |this, _, _| {
                    if let Some(phrase) = this.selected_word.take() {
                        let _ = this.shared.store().delete_word(&phrase);
                        this.stale = true;
                    }
                }),
            )))
            .into_any_element()
    }

    /// What answering a question with Ja does.
    fn accept(&mut self) {
        let Some(confirm) = self.confirm.take() else {
            return;
        };
        match confirm {
            Confirm::Download(id) => self.send(Event::Summarize(id)),
            Confirm::DownloadForRewriting => self.set_polish(true),
            Confirm::RecognizeVoices => self.set_recognize(true),
            Confirm::DeleteTask(id, _) => {
                if self.shared.store().delete_task(id).is_err() {
                    self.problem = Some("Diese Aufgabe konnte nicht gelöscht werden.".to_string());
                }
                self.editing_task = None;
                self.stale = true;
            }
            Confirm::DeleteVoice(person, _) => {
                if self.shared.store().delete_known_voice(person).is_err() {
                    self.problem = Some("Diese Stimme konnte nicht vergessen werden.".to_string());
                }
                self.stale = true;
            }
            Confirm::UseClaude => {
                if set_summary_engine(&self.shared.store(), SummaryEngine::Claude).is_ok() {
                    self.engine = SummaryEngine::Claude;
                }
            }
            Confirm::Delete(id, _) => {
                self.player.forget();
                self.playing = None;
                self.send(Event::Delete(id));
                self.selected_meeting = None;
                self.stale = true;
            }
        }
    }

    /// The question that's asked, if one is, and else a problem to report.
    fn dialogs(&mut self, t: &Tokens, cx: &mut Context<Self>) -> Option<AnyElement> {
        if let Some(confirm) = &self.confirm {
            let (title, words) = match confirm {
                Confirm::Download(_) => (
                    "Sprachmodell herunterladen?".to_string(),
                    format!("Zusammenfassungen nutzen ein Sprachmodell, das auf diesem Computer läuft. Es wird einmalig heruntergeladen, etwa {}, und deine Meetings werden nie hochgeladen.", language_model_size()),
                ),
                Confirm::RecognizeVoices => (
                    "Stimmen wiedererkennen?".to_string(),
                    "Lokalschrift erstellt ab jetzt in Meetings einen Stimmabdruck von jedem Sprecher, auch von dir, und merkt sich die, die du benennst. Ein Stimmabdruck ist ein biometrisches Datum über eine Person, und das Speichern kann ihre Zustimmung erfordern, prüfe also, ob das für deine Meetings erlaubt ist. Er bleibt verschlüsselt auf diesem Computer, und du kannst dies hier wieder ausschalten und jede Person vergessen.".to_string(),
                ),
                Confirm::DeleteTask(_, what) => (
                    "Diese Aufgabe löschen?".to_string(),
                    format!("\u{201e}{what}\u{201c} löschen? Sie bleibt weg, auch wenn das Meeting erneut zusammengefasst wird."),
                ),
                Confirm::DeleteVoice(_, name) => (
                    "Diese Stimme vergessen?".to_string(),
                    format!("Die Stimme von \u{201e}{name}\u{201c} vergessen? Meetings behalten den Namen, aber Lokalschrift schlägt ihn nicht mehr vor."),
                ),
                Confirm::DownloadForRewriting => (
                    "Sprachmodell herunterladen?".to_string(),
                    format!("Das Umformulieren nutzt ein Sprachmodell, das auf diesem Computer läuft. Es wird einmalig heruntergeladen, etwa {}, und nichts, was du sagst, wird hochgeladen.", language_model_size()),
                ),
                Confirm::UseClaude => (
                    "Transkripte an Claude senden?".to_string(),
                    "Bei jeder Zusammenfassung gehen das Transkript und die Sprechernamen über dein Claude-Code-Konto an Anthropic, zu den Bedingungen und Datenschutzeinstellungen dieses Kontos, die Lokalschrift nicht ändern kann. Das zählt auch auf dessen Nutzung. Claude Code speichert nichts auf diesem Computer, und das Audio bleibt hier. Stelle sicher, dass das für deine Meetings erlaubt ist und die Beteiligten davon wissen. Du kannst das hier wieder ausschalten.".to_string(),
                ),
                Confirm::Delete(_, name) => ("Meeting löschen".to_string(), format!("\u{201e}{name}\u{201c} und sein Transkript löschen?")),
            };
            let body = column().child(text(words, t.text)).child(
                row()
                    .child(button(
                        "Ja",
                        true,
                        t,
                        self.act(cx, |this, _, _| this.accept()),
                    ))
                    .child(button(
                        "Nein",
                        true,
                        t,
                        self.act(cx, |this, _, _| this.confirm = None),
                    )),
            );
            return Some(dialog(&title, body.into_any_element(), t));
        }
        let problem = self.problem.clone()?;
        let body = column()
            .child(text(problem, t.text))
            .child(row().child(button(
                "OK",
                true,
                t,
                self.act(cx, |this, _, _| this.problem = None),
            )));
        Some(dialog(WINDOW_TITLE, body.into_any_element(), t))
    }

    /// What's inside the window.
    fn contents(&mut self, t: &Tokens, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.reload();
        let tabs = row().gap(px(4.0)).children(
            [
                (Tab::History, "Verlauf"),
                (Tab::Meetings, "Meetings"),
                (Tab::Tasks, "Aufgaben"),
                (Tab::Dictionary, "Wörterbuch"),
                (Tab::Settings, "Einstellungen"),
            ]
            .map(|(tab, label)| {
                selectable(
                    label,
                    self.tab == tab,
                    t,
                    self.act(cx, move |this, _, _| {
                        this.tab = tab;
                        this.stale = true;
                    }),
                )
            }),
        );
        let page = match self.tab {
            Tab::History => self.history_page(t, window, cx),
            Tab::Tasks => self.tasks_page(t, window, cx),
            Tab::Dictionary => self.dictionary_page(t, window, cx),
            Tab::Settings => self.settings_page(t, window, cx),
            Tab::Meetings => {
                let list = self.meetings_list(t, window, cx);
                let detail = self.meeting_detail(t, window, cx);
                row()
                    .size_full()
                    .items_start()
                    .gap(px(LINE_GAP))
                    .child(div().w(px(280.0)).flex_none().h_full().child(list))
                    .child(div().px(px(LINE_GAP)).h_full().child(vertical_separator(t)))
                    .child(div().flex_1().min_w_0().h_full().child(detail))
                    .into_any_element()
            }
        };
        div()
            .size_full()
            .p(px(PAGE_MARGIN))
            .flex()
            .flex_col()
            .gap(px(LINE_GAP))
            .child(tabs)
            .child(separator(t))
            .child(div().flex_1().min_h_0().pt(px(LINE_GAP)).child(page))
            .into_any_element()
    }

    /// The window's drop-down lists, right-click menu and questions, over the page.
    fn overlays(&mut self, t: &Tokens, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut overlays = Vec::new();
        if self.open_menu.is_some() || self.context_menu.is_some() {
            // A click anywhere else closes what's open, and does nothing else.
            overlays.push(
                div()
                    .id("backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            this.open_menu = None;
                            this.context_menu = None;
                            cx.notify();
                        }),
                    )
                    .into_any_element(),
            );
        }
        if let Some((part, position)) = self.context_menu {
            overlays.push(
                deferred(
                    anchored()
                        .position(position)
                        .snap_to_window_with_margin(px(8.0))
                        .child(
                            div()
                                .id("context-menu")
                                .occlude()
                                .p(px(4.0))
                                .bg(t.panel)
                                .border_1()
                                .border_color(t.line)
                                .rounded(px(6.0))
                                .shadow_md()
                                .child(selectable(
                                    "Wort korrigieren…",
                                    false,
                                    t,
                                    self.act(cx, move |this, _, _| {
                                        this.context_menu = None;
                                        this.correcting = Some(Correction {
                                            part,
                                            word: String::new(),
                                            replacement: String::new(),
                                            add_to_dictionary: true,
                                        });
                                    }),
                                )),
                        ),
                )
                .with_priority(1)
                .into_any_element(),
            );
        }
        overlays.extend(self.dialogs(t, cx));
        overlays
    }
}

/// A list that scrolls inside its page, taking the room the page has left.
fn scroll_area(id: &'static str, children: Vec<AnyElement>) -> AnyElement {
    div()
        .id(id)
        .flex_1()
        .min_h_0()
        .w_full()
        .overflow_y_scrollbar()
        // gpui-component keeps a scroll position per line of code unless given an id, and every list
        // is made on this one line. Without it, the meetings list and the transcript beside it shared
        // one position, and the scrollbar measured the wrong list.
        .id(id)
        .child(column().pr(px(12.0)).children(children))
        .into_any_element()
}

/// A question or message in the middle of the window, which has to be answered first.
fn dialog(title: &str, body: AnyElement, t: &Tokens) -> AnyElement {
    div()
        .id("dialog-backdrop")
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .id("dialog")
                .w(px(460.0))
                .max_h(px(WINDOW_HEIGHT - 2.0 * PAGE_MARGIN))
                .flex()
                .flex_col()
                .gap(px(LINE_GAP))
                .p(px(ITEM_GAP))
                .bg(t.panel)
                .border_1()
                .border_color(t.line)
                .rounded(px(6.0))
                .shadow_lg()
                .child(strong(title.to_string(), t))
                .child(separator(t))
                .child(body),
        )
        .into_any_element()
}

impl Fields for MainWindow {
    fn inputs(&mut self) -> &mut HashMap<FieldId, Entity<InputState>> {
        &mut self.inputs
    }

    fn text_mut(&mut self, id: FieldId) -> Option<&mut String> {
        Some(match id {
            FieldId::HistorySearch => &mut self.history_search,
            FieldId::Phrase => &mut self.phrase,
            FieldId::Replacement => &mut self.replacement,
            FieldId::MeetingSearch => &mut self.meeting_search,
            FieldId::Title => &mut self.title,
            FieldId::SpeakerName => &mut self.speaker_name,
            FieldId::NewWho => &mut self.new_task.who,
            FieldId::NewWhat => &mut self.new_task.what,
            FieldId::NewDue => &mut self.new_task.due,
            FieldId::EditWho => &mut self.editing_task.as_mut()?.1.who,
            FieldId::EditWhat => &mut self.editing_task.as_mut()?.1.what,
            FieldId::EditDue => &mut self.editing_task.as_mut()?.1.due,
            FieldId::TaskSearch => &mut self.task_filter.search,
            FieldId::Wrong => &mut self.correcting.as_mut()?.word,
            FieldId::Right => &mut self.correcting.as_mut()?.replacement,
            FieldId::ServerUrl => &mut self.server.url,
            FieldId::ServerModel => &mut self.server.model,
            FieldId::ServerKey => &mut self.server.key,
            FieldId::Passphrase => &mut self.backup.passphrase,
            FieldId::Repeat => &mut self.backup.repeat,
            FieldId::RestorePassphrase => &mut self.backup.restore_passphrase,
        })
    }

    fn edited(&mut self, id: FieldId) {
        match id {
            FieldId::HistorySearch | FieldId::MeetingSearch => self.stale = true,
            FieldId::ServerUrl | FieldId::ServerModel | FieldId::ServerKey
                if set_server_settings(&self.shared.store(), &self.server).is_err() =>
            {
                self.problem = Some(
                    "Die Einstellungen des Servers konnten nicht gespeichert werden.".to_string(),
                );
            }
            _ => {}
        }
    }

    fn left(&mut self, id: FieldId) {
        if id == FieldId::Title {
            self.rename_meeting();
        }
    }
}

impl Render for MainWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        look::begin_frame();
        let t = match self.theme {
            Some(dark) => Tokens::new(dark),
            None => Tokens::of(window.appearance()),
        };
        if self.dark != Some(t.dark) {
            self.dark = Some(t.dark);
            look::apply_component_theme(&t, cx);
        }
        let root = div()
            .id("window")
            .relative()
            .size_full()
            .bg(t.panel)
            .font_family(look::FONT)
            .text_size(px(look::TEXT_SIZE))
            .text_color(t.text);
        // Nothing is read or drawn before whoever is here has confirmed who they are, and the window
        // doesn't stay up.
        if self.shared.locked.load(Ordering::SeqCst) {
            take_window_off_screen(&self.shared);
            // Confirming who's there can have finished just now, which showed it before that line.
            if self.shared.locked.load(Ordering::SeqCst) {
                self.forget_what_was_shown();
                return root;
            }
            show_window(&self.shared);
        }
        let contents = self.contents(&t, window, cx);
        let overlays = self.overlays(&t, cx);
        let correction = self.correction_dialog(&t, window, cx);
        root.child(contents).children(overlays).children(correction)
    }
}

pub use backup_page::run_restore;

/// Run the window on this thread until the program exits. The window starts hidden, and shows
/// once someone opens it from the tray.
pub fn run(shared: Arc<Shared>) {
    // gpui panics when it can't set up DirectX, before any window exists, rather than returning an
    // error.
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        gpui_platform::application()
            .with_assets(look::Icons)
            .with_quit_mode(gpui::QuitMode::Explicit)
            .run(move |cx: &mut gpui::App| {
                gpui_component::init(cx);
                look::load_font(cx);
                if let Err(error) = open(Arc::clone(&shared), cx) {
                    without_window(&format!("{error:#}"));
                }
            });
    }));
    if ran.is_err() {
        without_window("the window's toolkit stopped while starting");
        // Dictation and the tray run on threads of their own, so this one only has to stay.
        loop {
            std::thread::park();
        }
    }
}

/// Say that the window can't open. Dictation and the tray don't need it, so they keep running.
fn without_window(error: &str) {
    crate::log::error(&format!("the window couldn't open: {error}"));
    crate::shell::send(crate::shell::Command::Notify(
        "Das Fenster von Lokalschrift konnte nicht geöffnet werden, das Diktat funktioniert aber weiterhin. Oft fehlt ein Grafiktreiber mit DirectX 10.1 oder neuer.".to_string(),
    ));
}

/// Size a hidden window so its inside is `width` by `height` at its screen's scale, centered in the
/// screen's work area. gpui only places a window that opens hidden once gpui itself shows it, and
/// Lokalschrift shows it through Windows, from the tray's thread, so it would otherwise come up at
/// whatever size Windows picks.
fn place(hwnd: isize, width: f32, height: f32) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GWL_STYLE, GetWindowLongW, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos,
    };
    // SAFETY: `hwnd` is this program's window, and every struct is sized as Windows expects.
    unsafe {
        let dpi = GetDpiForWindow(hwnd as _).max(96);
        let scale = dpi as f32 / 96.0;
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: (width * scale).round() as i32,
            bottom: (height * scale).round() as i32,
        };
        let style = GetWindowLongW(hwnd as _, GWL_STYLE) as u32;
        let extended = GetWindowLongW(hwnd as _, GWL_EXSTYLE) as u32;
        AdjustWindowRectExForDpi(&mut rect, style, 0, extended, dpi);
        let (outer_width, outer_height) = (rect.right - rect.left, rect.bottom - rect.top);
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..std::mem::zeroed()
        };
        let area = if GetMonitorInfoW(
            MonitorFromWindow(hwnd as _, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        ) != 0
        {
            monitor.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: outer_width,
                bottom: outer_height,
            }
        };
        let left = area.left + ((area.right - area.left) - outer_width).max(0) / 2;
        let top = area.top + ((area.bottom - area.top) - outer_height).max(0) / 2;
        SetWindowPos(
            hwnd as _,
            std::ptr::null_mut(),
            left,
            top,
            outer_width,
            outer_height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

/// The window's handle, for showing and hiding it through Windows.
fn hwnd_of(window: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

fn open(shared: Arc<Shared>, cx: &mut gpui::App) -> anyhow::Result<()> {
    use futures::StreamExt;
    let bounds = gpui::Bounds::centered(None, gpui::size(px(WINDOW_WIDTH), px(WINDOW_HEIGHT)), cx);
    let options = gpui::WindowOptions {
        window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
        titlebar: Some(gpui::TitlebarOptions {
            title: Some(WINDOW_TITLE.into()),
            ..Default::default()
        }),
        window_min_size: Some(gpui::size(px(480.0), px(320.0))),
        show: false,
        focus: false,
        ..Default::default()
    };
    let view_shared = Arc::clone(&shared);
    let mut view = None;
    let mut hwnd = None;
    let handle = cx.open_window(options, |window, cx| {
        hwnd = hwnd_of(window);
        let close_shared = Arc::clone(&view_shared);
        window.on_window_should_close(cx, move |_, _| {
            // Keep running in the tray.
            hide_window(&close_shared);
            false
        });
        let main = cx.new(|_| MainWindow::new(Arc::clone(&view_shared)));
        view = Some(main.downgrade());
        cx.new(|cx| gpui_component::Root::new(main, window, cx))
    })?;
    let view = view.ok_or_else(|| anyhow::anyhow!("the window has no view"))?;
    let hwnd = hwnd.ok_or_else(|| anyhow::anyhow!("the window has no handle to show it with"))?;
    // On its own turn rather than inside this update, as gpui only hears of the new size while it isn't
    // busy. Only then is the window known to the rest of Lokalschrift, so nothing shows it earlier.
    let place_shared = Arc::clone(&shared);
    let place_view = view.clone();
    cx.spawn(async move |cx| {
        place(hwnd, WINDOW_WIDTH, WINDOW_HEIGHT);
        place_shared.window.store(hwnd, Ordering::SeqCst);
        // Before anything can be shown, and it stays set while the window is hidden.
        let _ = place_view.update(cx, |main, cx| {
            main.apply_protection();
            cx.notify();
        });
        if !place_shared.locked.load(Ordering::SeqCst) {
            show_window(&place_shared);
        }
    })
    .detach();
    let _ = handle.update(cx, |_, window, cx| {
        window
            .observe_window_appearance(|window, _| window.refresh())
            .detach();
        let _ = cx;
    });

    // Background threads wake the window through this, when what it shows may have changed.
    let (wake, mut woken) = futures::channel::mpsc::unbounded::<()>();
    *shared.repaint.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(move || {
        let _ = wake.unbounded_send(());
    }));
    let woken_view = view.clone();
    cx.spawn(async move |cx| {
        while woken.next().await.is_some() {
            if woken_view.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        }
    })
    .detach();

    // Keep progress text and the recording's time moving, and move a minimized window to the tray.
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(500))
                .await;
            move_to_tray_if_minimized(&shared);
            if view.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        }
    })
    .detach();
    Ok(())
}
