//! The window driven as someone would: clicking and typing, in a window that exists only in memory,
//! so nothing shows on the screen and the real clipboard stays alone.

use super::look::{
    Control, FIELD_DARK, FIELD_LIGHT, HINT_GRAY_DARK, HINT_GRAY_LIGHT, OUTLINE_DARK, OUTLINE_LIGHT,
    PANEL_DARK, PANEL_LIGHT, QUIET_GRAY_DARK, QUIET_GRAY_LIGHT, SPEAKER_COLORS_DARK,
    SPEAKER_COLORS_LIGHT, drawn_controls, drawn_texts,
};
use super::meetings_page::{no_suggestion_text, suggestion_text, voice_note};
use super::settings_page::{SETTINGS_SECTIONS, size_text};
use super::*;
use crate::app::ModelPack;
use crate::test_support::temp_dir;
use gpui::{Modifiers, TestAppContext, VisualTestContext, size};

const MADE_UP: &str = "## Zusammenfassung\nErfunden.\n\n## Aufgaben\n- Mira: Unterlagen, bis Freitag\n- Tobias: Raum buchen";

/// The window, open on made-up data.
struct Page {
    cx: VisualTestContext,
    view: Entity<MainWindow>,
}

impl Page {
    fn open(shared: Arc<Shared>, cx: &mut TestAppContext) -> Page {
        Page::open_at(shared, cx, 1000.0, 700.0)
    }

    fn open_at(shared: Arc<Shared>, cx: &mut TestAppContext, width: f32, height: f32) -> Page {
        cx.update(gpui_component::init);
        let mut view = None;
        let window = cx.add_window(|window, cx| {
            let main = cx.new(|_| MainWindow::new(shared));
            view = Some(main.clone());
            gpui_component::Root::new(main, window, cx)
        });
        let mut page = Page {
            cx: VisualTestContext::from_window(window.into(), cx),
            view: view.unwrap(),
        };
        page.cx.simulate_resize(size(px(width), px(height)));
        page.settle();
        page
    }

    /// Let everything that's waiting happen, and draw the window again.
    fn settle(&mut self) {
        for _ in 0..2 {
            self.cx.run_until_parked();
            self.cx.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        self.cx.run_until_parked();
    }

    fn state<R>(&mut self, read: impl FnOnce(&MainWindow) -> R) -> R {
        self.view.read_with(&self.cx, |main, _| read(main))
    }

    /// Change the window's state directly, then draw it.
    fn change(&mut self, change: impl FnOnce(&mut MainWindow)) {
        self.view.update(&mut self.cx, |main, cx| {
            change(main);
            cx.notify();
        });
        self.settle();
    }

    fn shows(&self, text: &str) -> bool {
        drawn_texts().iter().any(|shown| shown.contains(text))
    }

    fn controls(&self, kind: &str) -> Vec<Control> {
        drawn_controls()
            .into_iter()
            .filter(|control| control.kind == kind)
            .collect()
    }

    /// The `nth` control with this label, of any kind, in the order they're drawn.
    fn find(&self, label: &str, nth: usize) -> Control {
        drawn_controls()
            .into_iter()
            .filter(|control| control.label == label)
            .nth(nth)
            .unwrap_or_else(|| panic!("no control {label:?} number {nth}"))
    }

    fn bounds(&mut self, control: &Control) -> gpui::Bounds<Pixels> {
        let key: &'static str = Box::leak(control.key.clone().into_boxed_str());
        self.cx
            .debug_bounds(key)
            .unwrap_or_else(|| panic!("{:?} isn't on the screen", control.label))
    }

    fn click_control(&mut self, control: &Control) {
        let center = self.bounds(control).center();
        self.cx.simulate_click(center, Modifiers::none());
        self.settle();
    }

    fn click(&mut self, label: &str) {
        self.click_nth(label, 0);
    }

    fn click_nth(&mut self, label: &str, nth: usize) {
        let control = self.find(label, nth);
        self.click_control(&control);
    }

    /// The last control with this label, such as a section in Settings rather than the tab of the
    /// same name.
    fn click_last(&mut self, label: &str) {
        let control = drawn_controls()
            .into_iter()
            .rev()
            .find(|control| control.label == label)
            .unwrap_or_else(|| panic!("no control {label:?}"));
        self.click_control(&control);
    }

    fn disabled(&self, label: &str) -> bool {
        !self.find(label, 0).enabled
    }

    /// Click into a field and type.
    fn type_into(&mut self, field: &Control, words: &str) {
        self.click_control(field);
        self.cx.simulate_input(words);
        self.settle();
    }

    fn open_settings(&mut self, section: SettingsSection) {
        self.click("Einstellungen");
        self.change(|main| main.settings_section = section);
    }
}

/// A list with a made-up meeting's tasks, showing.
fn task_page(cx: &mut TestAppContext) -> (Arc<Shared>, i64, Page) {
    let shared = crate::app::shared_for_tests(&temp_dir());
    let id = {
        let store = shared.store();
        let id = store
            .create_meeting("Erfundene Runde", "done", None, None)
            .unwrap();
        store.set_summary(id, MADE_UP, false).unwrap();
        id
    };
    let mut page = Page::open(Arc::clone(&shared), cx);
    page.click("Aufgaben");
    (shared, id, page)
}

#[gpui::test]
fn the_tab_lists_who_what_and_when_and_the_link_goes_to_the_meeting(cx: &mut TestAppContext) {
    let (_shared, id, mut page) = task_page(cx);
    for text in ["Mira", "Unterlagen", "bis Freitag", "Tobias", "Raum buchen"] {
        assert!(page.shows(text), "{text}");
    }
    page.click("Erfundene Runde");
    assert_eq!(page.state(|main| main.tab), Tab::Meetings);
    assert_eq!(page.state(|main| main.selected_meeting), Some(id));
    assert_eq!(page.state(|main| main.view), MeetingView::Summary);
}

#[gpui::test]
fn a_meeting_heads_its_tasks_once_and_tasks_added_by_hand_have_their_own_heading(
    cx: &mut TestAppContext,
) {
    let (shared, _, mut page) = task_page(cx);
    let headings = |page: &Page, title: &str| {
        page.controls("link")
            .iter()
            .filter(|link| link.label == title)
            .count()
    };
    assert_eq!(headings(&page, "Erfundene Runde"), 1);
    assert!(!page.shows("Von Hand hinzugefügt"));

    let other = {
        let store = shared.store();
        let other = store
            .create_meeting("Zweite Runde", "done", None, None)
            .unwrap();
        store
            .set_summary(other, "## Aufgaben\n- Jan: Liste", false)
            .unwrap();
        store.add_task("Clara", "Eigene Aufgabe", "").unwrap();
        other
    };
    page.change(|main| main.stale = true);
    assert_eq!(headings(&page, "Erfundene Runde"), 1);
    assert_eq!(headings(&page, "Zweite Runde"), 1);
    assert!(page.shows("Von Hand hinzugefügt"));

    // Copied in the order it's listed, still without the headings.
    page.click("Diese Aufgaben kopieren");
    let copied = page.state(|main| main.copied.clone()).unwrap();
    let (mira, tobias) = (copied.find("Mira").unwrap(), copied.find("Tobias").unwrap());
    assert!(mira < tobias);
    assert!(copied.ends_with("- [ ] Clara: Eigene Aufgabe"), "{copied}");
    assert!(!copied.contains("Runde") && !copied.contains("Von Hand hinzugefügt"));

    // The heading of a meeting goes where its tasks' link went.
    page.click("Zweite Runde");
    assert_eq!(page.state(|main| main.selected_meeting), Some(other));
}

fn contrast(first: u32, second: u32) -> f32 {
    let brightness = |color: u32| {
        let channel = |value: u32| {
            let value = (value & 0xff) as f32 / 255.0;
            if value <= 0.03928 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(color >> 16) + 0.7152 * channel(color >> 8) + 0.0722 * channel(color)
    };
    let (a, b) = (brightness(first), brightness(second));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn what_is_read_stands_out_enough_in_light_and_dark() {
    const AT_LEAST: f32 = 4.5;
    let panels = [PANEL_DARK, PANEL_LIGHT];
    let fields = [FIELD_DARK, FIELD_LIGHT];
    for (theme, speakers) in [SPEAKER_COLORS_DARK, SPEAKER_COLORS_LIGHT]
        .iter()
        .enumerate()
    {
        for color in speakers {
            assert!(contrast(*color, panels[theme]) >= AT_LEAST, "{color:06x}");
        }
    }
    for (theme, gray) in [QUIET_GRAY_DARK, QUIET_GRAY_LIGHT].iter().enumerate() {
        assert!(contrast(*gray, panels[theme]) >= AT_LEAST, "{gray:06x}");
    }
    for (theme, gray) in [HINT_GRAY_DARK, HINT_GRAY_LIGHT].iter().enumerate() {
        assert!(contrast(*gray, fields[theme]) >= AT_LEAST, "{gray:06x}");
    }
    // A control's edge needs less than text does.
    for (theme, outline) in [OUTLINE_DARK, OUTLINE_LIGHT].iter().enumerate() {
        assert!(contrast(*outline, panels[theme]) >= 3.0, "{outline:06x}");
    }
}

/// Every control on the current page ends inside the window.
fn assert_fits(page: &mut Page, width: f32, height: f32, name: &str) {
    for control in drawn_controls() {
        // Words in a transcript and choices in a list that's closed aren't controls on the page.
        if control.kind == "part" {
            continue;
        }
        let key: &'static str = Box::leak(control.key.clone().into_boxed_str());
        let Some(bounds) = page.cx.debug_bounds(key) else {
            continue;
        };
        // The page keeps its margin at the right.
        let right = f32::from(bounds.right());
        assert!(
            right <= width - PAGE_MARGIN + 0.5,
            "{name}: {:?} ends at {right}",
            control.label
        );
        let bottom = f32::from(bounds.bottom());
        assert!(
            bottom <= height + 0.5,
            "{name}: {:?} ends at {bottom} down",
            control.label
        );
    }
}

#[gpui::test]
fn the_longer_german_labels_fit_the_window_it_opens_at(cx: &mut TestAppContext) {
    let shared = crate::app::shared_for_tests(&temp_dir());
    let id = {
        let store = shared.store();
        let id = store
            .create_meeting("Erfundene Runde", "done", None, None)
            .unwrap();
        store.set_summary(id, MADE_UP, false).unwrap();
        id
    };
    // With audio kept, so that every button of a meeting shows.
    let directory = shared.meeting_dir(id);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("mic.enc"), b"x").unwrap();
    let mut page = Page::open_at(Arc::clone(&shared), cx, WINDOW_WIDTH, WINDOW_HEIGHT);
    for tab in ["Verlauf", "Aufgaben", "Wörterbuch", "Meetings"] {
        // The tab, as Settings also has a section called Meetings.
        page.click_nth(tab, 0);
        assert_fits(&mut page, WINDOW_WIDTH, WINDOW_HEIGHT, tab);
    }
    page.click("Einstellungen");
    for (_, section) in SETTINGS_SECTIONS {
        // In the list of sections, as Meetings is also a tab.
        page.click_last(section);
        assert_fits(&mut page, WINDOW_WIDTH, WINDOW_HEIGHT, section);
    }
    page.change(|main| main.tab = Tab::Meetings);
    page.change(|main| main.choose_meeting(id));
    assert_fits(&mut page, WINDOW_WIDTH, WINDOW_HEIGHT, "meeting");
    page.change(|main| main.view = MeetingView::Summary);
    assert_fits(&mut page, WINDOW_WIDTH, WINDOW_HEIGHT, "summary");
    assert!(page.shows("Sprecher neu trennen"));
    // The list of meetings is 280 wide, and the meeting starts right after it.
    let import = page.find("Datei importieren", 0);
    let right = f32::from(page.bounds(&import).right());
    assert!(
        right <= PAGE_MARGIN + 280.0,
        "the import button ends at {right}"
    );
}

#[gpui::test]
fn a_meeting_without_a_title_can_still_be_reached(cx: &mut TestAppContext) {
    let shared = crate::app::shared_for_tests(&temp_dir());
    let id = {
        let store = shared.store();
        let id = store.create_meeting("", "done", None, None).unwrap();
        store.set_summary(id, MADE_UP, false).unwrap();
        id
    };
    let mut page = Page::open(Arc::clone(&shared), cx);
    page.click("Aufgaben");
    page.click("Meeting ohne Titel");
    assert_eq!(page.state(|main| main.selected_meeting), Some(id));
}

#[gpui::test]
fn whisper_can_be_chosen_for_speech_and_says_what_it_costs(cx: &mut TestAppContext) {
    let shared = crate::app::shared_for_tests(&temp_dir());
    let mut page = Page::open(Arc::clone(&shared), cx);
    page.open_settings(SettingsSection::Dictation);
    assert_eq!(chosen_speech_model(&shared.store()).key, "parakeet");
    assert!(page.shows("6,2 % falsche W"));

    // The first choice on the page is the speech model.
    let choice = page.controls("combobox")[0].clone();
    page.click_control(&choice);
    page.click("Whisper turbo (genauer)");
    assert_eq!(chosen_speech_model(&shared.store()).key, "whisper");
    assert!(page.shows("sechsmal so langsam"));
    assert!(page.shows("0,8 GB"));
}

#[gpui::test]
fn writing_meetings_first_is_off_until_ticked_and_says_it_needs_whisper(cx: &mut TestAppContext) {
    const THE_BOX: &str = "Erst schreiben, dann den Sprechern zuordnen (Test)";
    let shared = crate::app::shared_for_tests(&temp_dir());
    let mut page = Page::open(Arc::clone(&shared), cx);
    page.open_settings(SettingsSection::Meetings);
    assert!(!crate::settings::writes_phrases_first(&shared.store()));
    assert!(page.shows("Wirkt nur, wenn unter Diktat Whisper"));

    page.click(THE_BOX);
    assert!(crate::settings::writes_phrases_first(&shared.store()));
    // With Parakeet chosen, meetings go on as before.
    assert!(!crate::settings::meetings_written_first(&shared.store()));

    page.click(THE_BOX);
    assert!(!crate::settings::writes_phrases_first(&shared.store()));
}

#[gpui::test]
fn a_drop_down_alone_in_a_settings_row_is_as_wide_as_its_label(cx: &mut TestAppContext) {
    let shared = crate::app::shared_for_tests(&temp_dir());
    let mut page = Page::open(shared, cx);
    page.open_settings(SettingsSection::Dictation);
    // The dictation key's choice is the only control in its row. Stretched, it would span most of
    // the 1000px window.
    let hotkey = page.controls("combobox")[1].clone();
    assert!(page.bounds(&hotkey).size.width < px(300.0));
}

#[gpui::test]
fn a_backup_waits_for_a_long_enough_passphrase_typed_twice(cx: &mut TestAppContext) {
    let shared = crate::app::shared_for_tests(&temp_dir());
    let mut page = Page::open(shared, cx);
    page.open_settings(SettingsSection::Backup);
    assert!(page.shows("Stimmabdrücke"));
    assert!(page.disabled("Sicherung erstellen…"));
    let fields = page.controls("password");
    page.type_into(&fields[0], "zu kurz");
    assert!(page.shows("Mindestens 10 Zeichen"));
    page.change(|main| main.backup = backup_page::BackupForm::default());
    page.type_into(&fields[0], "eine lange Passphrase");
    page.type_into(&fields[1], "eine lange Passphras");
    assert!(page.shows("stimmt nicht überein"));
    assert!(page.disabled("Sicherung erstellen…"));
    page.type_into(&fields[1], "e");
    assert!(!page.disabled("Sicherung erstellen…"));
}

#[gpui::test]
fn restoring_waits_for_a_file_and_isnt_offered_while_recording(cx: &mut TestAppContext) {
    let shared = crate::app::shared_for_tests(&temp_dir());
    shared.ui_state().recording_id = Some(1);
    let mut page = Page::open(Arc::clone(&shared), cx);
    page.open_settings(SettingsSection::Backup);
    assert!(page.disabled("Wiederherstellen"));
    assert!(page.shows("Während einer Meeting-Aufnahme"));
}

#[gpui::test]
fn about_shows_the_version(cx: &mut TestAppContext) {
    let shared = crate::app::shared_for_tests(&temp_dir());
    let mut page = Page::open(shared, cx);
    page.open_settings(SettingsSection::About);
    assert!(page.shows(concat!("Lokalschrift ", env!("CARGO_PKG_VERSION"))));
}

#[gpui::test]
fn the_screen_sharing_switch_covers_the_indicators_too(cx: &mut TestAppContext) {
    const THE_BOX: &str =
        "Fenster und Einblendungen beim Bildschirmteilen und in Screenshots ausblenden";
    let shared = crate::app::shared_for_tests(&temp_dir());
    let mut page = Page::open(Arc::clone(&shared), cx);
    page.open_settings(SettingsSection::General);
    assert!(protects_window(&shared.store()), "on by default");

    page.click(THE_BOX);
    assert!(!protects_window(&shared.store()));
    assert_eq!(crate::shell::queued_protection(), Some(false));
    // A window that only exists in memory has nothing Windows could hide, which the window says.
    // The message has to be answered before anything else on the page can be clicked.
    assert!(page.shows("Sichtschutz:"));
    page.click("OK");

    page.click(THE_BOX);
    assert!(protects_window(&shared.store()));
    assert_eq!(crate::shell::queued_protection(), Some(true));
}

#[gpui::test]
fn recognizing_stays_off_until_the_question_is_answered_with_ja(cx: &mut TestAppContext) {
    const THE_BOX: &str = "Stimmen in späteren Meetings wiedererkennen";
    let shared = crate::app::shared_for_tests(&temp_dir());
    let mut page = Page::open(Arc::clone(&shared), cx);
    // Both the tab and the section are called "Meetings".
    page.open_settings(SettingsSection::Meetings);
    assert!(!recognizes_voices(&shared.store()), "off by default");

    page.click(THE_BOX);
    assert!(page.shows("auch von dir"), "says it covers your voice");
    assert!(
        !recognizes_voices(&shared.store()),
        "asking turns nothing on"
    );

    page.click("Nein");
    assert!(!page.shows("auch von dir"));
    assert!(!recognizes_voices(&shared.store()));

    page.click(THE_BOX);
    page.click("Ja");
    assert!(recognizes_voices(&shared.store()));

    // Turning it off needs no question.
    page.click(THE_BOX);
    assert!(!page.shows("auch von dir"));
    assert!(!recognizes_voices(&shared.store()));
}

#[gpui::test]
fn saved_speakers_are_listed_and_can_be_forgotten_one_by_one(cx: &mut TestAppContext) {
    let shared = crate::app::shared_for_tests(&temp_dir());
    let mut page = Page::open(Arc::clone(&shared), cx);
    page.click("Einstellungen");
    page.click("Sprecher");
    assert!(page.shows("Noch keine"));

    {
        let mut store = shared.store();
        let id = store.create_meeting("a", "done", None, None).unwrap();
        let voice = |speaker: &str, print: Vec<f32>| crate::meetings::VoicePrint {
            speaker: speaker.to_string(),
            seconds: 60.0,
            print,
        };
        store
            .set_meeting_voices(
                id,
                "eres2net",
                &[voice("1", vec![1.0, 0.0]), voice("2", vec![0.0, 1.0])],
            )
            .unwrap();
        store.remember_voice(id, "1", "Anna").unwrap();
        store.remember_voice(id, "2", "Berta").unwrap();
    }
    page.change(|main| main.stale = true);
    assert!(page.shows("Anna"));
    assert!(page.shows("Berta"));
    assert!(!page.shows("Noch keine"));
    assert!(page.shows("bis du sie vergisst"));

    page.click("Vergessen");
    page.click("Ja");
    assert!(!page.shows("Anna"));
    assert!(page.shows("Berta"));
}

#[gpui::test]
fn the_window_keeps_drawing_while_the_database_is_busy(cx: &mut TestAppContext) {
    let (shared, _, mut page) = task_page(cx);
    let holder = Arc::clone(&shared);
    let (held, is_held) = std::sync::mpsc::channel();
    let busy = std::thread::spawn(move || {
        let store = holder.store();
        store
            .add_task("Clara", "Während es beschäftigt war", "")
            .unwrap();
        held.send(()).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(2));
        drop(store.add_task("Jan", "Noch eine", ""));
    });
    is_held.recv().unwrap();

    let started = std::time::Instant::now();
    page.change(|main| main.stale = true);
    page.click("Verlauf");
    page.click("Aufgaben");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(1),
        "the window waited for the database"
    );
    // What it already had stays on the screen.
    assert!(page.shows("Unterlagen"));
    assert!(!page.shows("Während es beschäftigt war"));

    // And it catches up once the database is free.
    busy.join().unwrap();
    page.settle();
    assert!(page.shows("Während es beschäftigt war"));
}

#[test]
fn you_are_addressed_as_du_in_a_suggestion() {
    let none = HashMap::new();
    assert_eq!(
        suggestion_text(ME, "Kilian", &none),
        "Du klingst wie Kilian."
    );
    assert_eq!(
        suggestion_text("2", "Anna", &none),
        "Sprecher 2 klingt wie Anna."
    );
}

#[test]
fn a_note_says_what_became_of_a_voice_and_what_to_do() {
    let saved = voice_note("Anna", Some(Remembered::Saved), false);
    assert!(saved.contains("Stimme von Anna gemerkt"), "{saved}");
    let off = voice_note("Anna", None, false);
    assert!(
        off.contains("nicht gemerkt") && off.contains("Einstellungen unter Meetings"),
        "{off}"
    );
    let short = voice_note(
        "Anna",
        Some(Remembered::TooLittleSpeech { seconds: 4.2 }),
        false,
    );
    assert!(
        short.contains("nur 4 Sekunden") && short.contains("mindestens 10"),
        "{short}"
    );
    let fillers = voice_note(
        "Anna",
        Some(Remembered::TooLittleSpeech { seconds: 0.0 }),
        false,
    );
    assert!(fillers.contains("nur kurze Einwürfe"), "{fillers}");
    assert!(fillers.contains("Benenne sie"), "{fillers}");
    let later = voice_note("Anna", Some(Remembered::NoPrint), false);
    assert!(later.contains("im nächsten Meeting"), "{later}");
    let again = voice_note("Anna", Some(Remembered::NoPrint), true);
    assert!(again.contains("Sprecher neu trennen"), "{again}");
}

/// A made-up meeting, showing, with voice prints or without.
fn meeting_page(
    cx: &mut TestAppContext,
    recognize: bool,
    voices: &[crate::meetings::VoicePrint],
) -> (Arc<Shared>, i64, Page) {
    let shared = crate::app::shared_for_tests(&temp_dir());
    let id = {
        let mut store = shared.store();
        let id = store.create_meeting("Runde", "done", None, None).unwrap();
        store
            .finish_meeting(
                id,
                &[Utterance {
                    start: 0.0,
                    end: 3.0,
                    speaker: "1".to_string(),
                    text: "Guten Morgen".to_string(),
                }],
            )
            .unwrap();
        store.set_meeting_voices(id, "m", voices).unwrap();
        id
    };
    let mut page = Page::open(Arc::clone(&shared), cx);
    page.change(|main| {
        main.recognize = recognize;
        main.tab = Tab::Meetings;
        main.choose_meeting(id);
    });
    (shared, id, page)
}

fn print_of(speaker: &str, seconds: f64) -> crate::meetings::VoicePrint {
    crate::meetings::VoicePrint {
        speaker: speaker.to_string(),
        seconds,
        print: vec![1.0, 0.0],
    }
}

fn rename_first_speaker(page: &mut Page, name: &str) {
    page.change(|main| main.speaker = Some("1".to_string()));
    let field = page
        .controls("input")
        .into_iter()
        .find(|field| field.label == "Name für diesen Sprecher")
        .unwrap();
    page.type_into(&field, name);
    page.click("Umbenennen");
}

#[gpui::test]
fn naming_a_speaker_says_right_away_whether_their_voice_was_remembered(cx: &mut TestAppContext) {
    let (shared, _, mut page) = meeting_page(cx, true, &[print_of("1", 60.0)]);
    rename_first_speaker(&mut page, "Anna");
    assert!(page.shows("Stimme von Anna gemerkt"));
    assert_eq!(shared.store().known_voices().unwrap()[0].name, "Anna");
    // The field is empty again for the next name.
    assert!(page.state(|main| main.speaker_name.is_empty()));
}

#[gpui::test]
fn naming_a_speaker_with_too_little_speech_says_so(cx: &mut TestAppContext) {
    let (shared, _, mut page) = meeting_page(cx, true, &[print_of("1", 4.0)]);
    rename_first_speaker(&mut page, "Anna");
    assert!(page.shows("nur 4 Sekunden"));
    assert!(shared.store().known_voices().unwrap().is_empty());

    // And Settings lists the name with the reason.
    page.change(|main| {
        main.tab = Tab::Settings;
        main.settings_section = SettingsSection::Speakers;
    });
    assert!(page.shows("Benannt, aber nicht gemerkt"));
    assert!(page.shows("Nur 4 Sekunden Sprache"));
}

#[gpui::test]
fn naming_a_speaker_with_recognizing_off_says_how_to_turn_it_on(cx: &mut TestAppContext) {
    let (shared, _, mut page) = meeting_page(cx, false, &[]);
    rename_first_speaker(&mut page, "Anna");
    assert!(page.shows("Das Wiedererkennen ist aus"));
    assert_eq!(
        shared.store().names_without_voice().unwrap()[0].seconds,
        None
    );
}

#[gpui::test]
fn a_meeting_says_why_nobody_was_suggested(cx: &mut TestAppContext) {
    let (shared, _, mut page) = meeting_page(cx, true, &[print_of("1", 60.0)]);
    {
        let mut store = shared.store();
        let other = store.create_meeting("Andere", "done", None, None).unwrap();
        let voice = crate::meetings::VoicePrint {
            speaker: "1".to_string(),
            seconds: 60.0,
            print: vec![0.0, 1.0],
        };
        store.set_meeting_voices(other, "m", &[voice]).unwrap();
        store.remember_voice(other, "1", "Anna").unwrap();
    }
    page.change(|main| main.stale = true);
    assert!(page.shows("Keine Stimme klingt ähnlich genug"));
    assert!(page.shows("Am nächsten kommt Anna mit 0,00, nötig sind 0,60"));

    page.change(|main| {
        main.recognize = false;
        main.stale = true;
    });
    assert!(page.shows("Das Wiedererkennen ist aus"));
}

#[gpui::test]
fn naming_someone_replaces_the_reason_rather_than_repeating_it(cx: &mut TestAppContext) {
    let (shared, _, mut page) = meeting_page(cx, true, &[]);
    {
        let mut store = shared.store();
        let other = store.create_meeting("Andere", "done", None, None).unwrap();
        store
            .set_meeting_voices(other, "m", &[print_of("1", 60.0)])
            .unwrap();
        store.remember_voice(other, "1", "Berta").unwrap();
    }
    page.change(|main| main.stale = true);
    assert!(page.shows("Kein Vorschlag"));
    rename_first_speaker(&mut page, "Anna");
    assert!(page.shows("Stimme von Anna nicht gemerkt"));
    assert!(!page.shows("Kein Vorschlag"));
}

#[test]
fn every_reason_for_no_suggestion_reads_as_something_to_do_or_know() {
    for (reason, text) in [
        (NoSuggestion::RecognizingOff, "Einstellungen unter Meetings"),
        (NoSuggestion::NoPrints, "keine Stimmabdrücke"),
        (NoSuggestion::OtherModel, "anderen Art"),
        (NoSuggestion::TooLittleSpeech, "mindestens 10 Sekunden"),
    ] {
        assert!(no_suggestion_text(&reason).contains(text), "{text}");
    }
}

/// A meeting whose speaker sounds like someone remembered from another one.
fn page_with_a_suggestion(cx: &mut TestAppContext) -> (Arc<Shared>, i64, Page) {
    let (shared, id, mut page) = meeting_page(cx, true, &[print_of("1", 60.0)]);
    {
        let mut store = shared.store();
        let other = store.create_meeting("Andere", "done", None, None).unwrap();
        store
            .set_meeting_voices(other, "m", &[print_of("1", 60.0)])
            .unwrap();
        store.set_speaker_name(other, "1", "Anna").unwrap();
        store.remember_voice(other, "1", "Anna").unwrap();
    }
    page.change(|main| main.stale = true);
    assert!(page.shows("Sprecher 1 klingt wie Anna"));
    // Nothing is taken over without a click.
    assert!(shared.store().speaker_names(id).unwrap().is_empty());
    (shared, id, page)
}

#[gpui::test]
fn unassigned_speech_is_shown_as_such_and_is_nobody_to_name(cx: &mut TestAppContext) {
    let shared = crate::app::shared_for_tests(&temp_dir());
    let id = {
        let mut store = shared.store();
        let id = store.create_meeting("Runde", "done", None, None).unwrap();
        let said = |start: f64, speaker: &str, text: &str| Utterance {
            start,
            end: start + 2.0,
            speaker: speaker.to_string(),
            text: text.to_string(),
        };
        store
            .finish_meeting(
                id,
                &[
                    said(0.0, UNASSIGNED, "Ja."),
                    said(3.0, "1", "Guten Morgen zusammen."),
                ],
            )
            .unwrap();
        id
    };
    let mut page = Page::open(Arc::clone(&shared), cx);
    page.change(|main| {
        main.tab = Tab::Meetings;
        main.choose_meeting(id);
    });
    assert!(page.shows("Nicht zugeordnet"));
    // The first in the list to name is the first person, not the unassigned speech before them.
    assert_eq!(
        page.state(|main| main.speaker.clone()).as_deref(),
        Some("1")
    );
    assert!(
        shared
            .store()
            .set_speaker_name(id, UNASSIGNED, "Anna")
            .is_err()
    );
}

#[gpui::test]
fn one_click_on_ja_names_the_speaker_and_strengthens_their_voice(cx: &mut TestAppContext) {
    let (shared, id, mut page) = page_with_a_suggestion(cx);
    page.click("Ja");
    assert_eq!(shared.store().speaker_names(id).unwrap()["1"], "Anna");
    assert!(!page.shows("klingt wie"));
    assert!(page.shows("Stimme von Anna gemerkt"));
    assert_eq!(shared.store().known_voices().unwrap()[0].seconds, 120.0);
}

#[gpui::test]
fn one_click_on_nein_turns_the_suggestion_down_for_good(cx: &mut TestAppContext) {
    let (shared, id, mut page) = page_with_a_suggestion(cx);
    page.click("Nein");
    assert!(shared.store().speaker_names(id).unwrap().is_empty());
    assert!(!page.shows("klingt wie"));
    // Turned down, it needs no explaining either.
    assert!(!page.shows("Kein Vorschlag"));
}

#[gpui::test]
fn the_note_goes_when_another_meeting_is_chosen(cx: &mut TestAppContext) {
    let (_, id, mut page) = meeting_page(cx, true, &[print_of("1", 60.0)]);
    rename_first_speaker(&mut page, "Anna");
    assert!(page.shows("gemerkt"));
    page.change(|main| main.choose_meeting(id));
    assert!(!page.shows("gemerkt"));
}

#[gpui::test]
fn a_right_click_on_a_part_offers_to_correct_a_word_in_it(cx: &mut TestAppContext) {
    let (shared, id, mut page) = meeting_page(cx, false, &[]);
    let part = page.controls("part")[0].clone();
    let center = page.bounds(&part).center();
    page.cx
        .simulate_mouse_down(center, MouseButton::Right, Modifiers::none());
    page.settle();
    page.click("Wort korrigieren…");
    assert!(page.shows("Wähle das falsche Wort aus"));

    // A word of the part can be picked rather than typed.
    page.click("Morgen");
    let right = page
        .controls("input")
        .into_iter()
        .rev()
        .find(|field| field.label.is_empty())
        .unwrap();
    page.type_into(&right, "Abend");
    page.click("Korrigieren");
    assert_eq!(
        shared.store().utterances(id).unwrap()[0].text,
        "Guten Abend"
    );
    // And it's in the dictionary, which the box is ticked for.
    assert!(
        shared
            .store()
            .dictionary()
            .unwrap()
            .contains(&("Morgen".to_string(), "Abend".to_string()))
    );
}

#[gpui::test]
fn a_ticked_task_goes_until_done_ones_are_asked_for(cx: &mut TestAppContext) {
    let (shared, _, mut page) = task_page(cx);
    // The first box is for showing done tasks, then each task has one.
    let first_task = page.controls("checkbox")[1].clone();
    page.click_control(&first_task);
    assert!(!page.shows("Unterlagen"));
    assert!(page.shows("Raum buchen"));
    assert!(shared.store().tasks().unwrap().iter().any(|task| task.done));

    page.click("Erledigte anzeigen");
    assert!(page.shows("Unterlagen"));
}

#[gpui::test]
fn a_task_is_changed_from_its_row(cx: &mut TestAppContext) {
    let (shared, _, mut page) = task_page(cx);
    page.click("Bearbeiten");
    // Adding has its three fields, and then the row being changed has its own.
    let what = page
        .controls("input")
        .into_iter()
        .filter(|field| field.label == "Was zu tun ist")
        .nth(1)
        .unwrap();
    page.click_control(&what);
    page.cx.simulate_keystrokes("ctrl-a");
    page.cx.simulate_input("Neuer Text");
    page.settle();
    page.click("Speichern");
    let tasks = shared.store().tasks().unwrap();
    assert!(tasks.iter().any(|task| task.what == "Neuer Text"));
    assert!(page.shows("Neuer Text"));
    assert!(page.state(|main| main.editing_task.is_none()));

    // And cancelling changes nothing.
    page.click("Bearbeiten");
    page.change(|main| main.editing_task.as_mut().unwrap().1.what = "Verworfen".to_string());
    page.click("Abbrechen");
    assert!(!page.shows("Verworfen"));
    assert_eq!(shared.store().tasks().unwrap().len(), 2);
}

#[gpui::test]
fn deleting_a_task_asks_first(cx: &mut TestAppContext) {
    let (shared, _, mut page) = task_page(cx);
    page.click("Löschen");
    assert!(page.shows("Diese Aufgabe löschen?"));
    page.click("Nein");
    assert_eq!(shared.store().tasks().unwrap().len(), 2);

    page.click("Löschen");
    page.click("Ja");
    assert_eq!(shared.store().tasks().unwrap().len(), 1);
    assert!(!page.shows("Diese Aufgabe löschen?"));
}

#[gpui::test]
fn a_typed_task_is_added_even_with_a_filter_on(cx: &mut TestAppContext) {
    let (shared, _, mut page) = task_page(cx);
    let search = page
        .controls("input")
        .into_iter()
        .find(|field| field.label == "Aufgaben durchsuchen")
        .unwrap();
    page.type_into(&search, "Raum");
    assert!(page.disabled("Hinzufügen"));

    for (label, words) in [
        ("Wer", "Clara"),
        ("Was zu tun ist", "Liste schreiben"),
        ("Bis wann", "Montag"),
    ] {
        let field = page
            .controls("input")
            .into_iter()
            .find(|field| field.label == label)
            .unwrap();
        page.type_into(&field, words);
    }
    page.click("Hinzufügen");
    let tasks = shared.store().tasks().unwrap();
    let added = tasks
        .iter()
        .find(|task| task.what == "Liste schreiben")
        .unwrap();
    assert_eq!(
        (
            added.who.as_str(),
            added.due.as_str(),
            added.meeting.is_none()
        ),
        ("Clara", "Montag", true)
    );
    assert!(page.shows("Liste schreiben"), "the search mustn't hide it");
    assert!(page.state(|main| main.new_task.what.is_empty()));
    assert!(page.state(|main| main.task_filter.search.is_empty()));
}

#[gpui::test]
fn one_person_can_be_chosen_and_what_shows_is_what_gets_copied(cx: &mut TestAppContext) {
    let (_shared, _, mut page) = task_page(cx);
    let people = page.controls("combobox")[0].clone();
    page.click_control(&people);
    // The choice in the list that just opened, not the name in Mira's row.
    page.click("Mira");
    assert!(page.shows("Unterlagen"));
    assert!(!page.shows("Raum buchen"));

    page.click("Diese Aufgaben kopieren");
    assert_eq!(
        page.state(|main| main.copied.clone()).as_deref(),
        Some("- [ ] Mira: Unterlagen, bis Freitag")
    );
}

#[gpui::test]
fn searching_narrows_the_list_and_copying_needs_something_listed(cx: &mut TestAppContext) {
    let (_shared, _, mut page) = task_page(cx);
    let search = page
        .controls("input")
        .into_iter()
        .find(|field| field.label == "Aufgaben durchsuchen")
        .unwrap();
    page.type_into(&search, "raum");
    assert!(page.shows("Raum buchen"));
    assert!(!page.shows("Unterlagen"));

    page.change(|main| main.task_filter.search = "gibt es nicht".to_string());
    assert!(page.shows("Keine Aufgabe zu sehen"));
    assert!(page.disabled("Diese Aufgaben kopieren"));
    page.click("Diese Aufgaben kopieren");
    assert_eq!(page.state(|main| main.copied.clone()), None);
}

#[gpui::test]
fn a_locked_window_shows_nothing_and_forgets_what_it_held(cx: &mut TestAppContext) {
    let (shared, _, mut page) = task_page(cx);
    assert!(page.shows("Unterlagen"));
    page.change(|main| {
        main.task_filter.search = "Unterlagen".to_string();
        main.new_task.what = "Entwurf".to_string();
        main.confirm = Some(Confirm::DeleteTask(1, "Unterlagen".to_string()));
    });

    shared.locked.store(true, Ordering::SeqCst);
    page.settle();
    assert!(!page.shows("Unterlagen"));
    assert!(!page.shows("Aufgaben"));
    page.state(|main| {
        assert!(main.tasks.is_empty());
        assert!(main.task_filter.search.is_empty());
        assert!(main.new_task.what.is_empty());
        assert!(main.confirm.is_none());
    });

    shared.locked.store(false, Ordering::SeqCst);
    page.settle();
    assert!(page.shows("Unterlagen"));
}

fn day(d: u32, m: u32, y: i32) -> chrono::NaiveDate {
    chrono::NaiveDate::from_ymd_opt(y, m, d).unwrap()
}

#[test]
fn the_history_goes_by_days_then_weeks_then_months() {
    // A Thursday.
    let today = day(12, 11, 2026);
    let group = |d| history_group(d, today);
    assert_eq!(group(today), ("Heute".to_string(), Period::Day));
    assert_eq!(
        group(day(11, 11, 2026)),
        ("Gestern".to_string(), Period::Day)
    );
    assert_eq!(group(day(9, 11, 2026)), ("Montag".to_string(), Period::Day));
    assert_eq!(
        group(day(8, 11, 2026)),
        ("Letzte Woche".to_string(), Period::Week)
    );
    assert_eq!(
        group(day(2, 11, 2026)),
        ("Letzte Woche".to_string(), Period::Week)
    );
    assert_eq!(
        group(day(1, 11, 2026)),
        ("Woche vom 26.10.".to_string(), Period::Week)
    );
    assert_eq!(
        group(day(12, 10, 2026)),
        ("Woche vom 12.10.".to_string(), Period::Week)
    );
    assert_eq!(
        group(day(11, 10, 2026)),
        ("Oktober 2026".to_string(), Period::Month)
    );
    assert_eq!(
        group(day(31, 12, 2025)),
        ("Dezember 2025".to_string(), Period::Month)
    );
    // A clock set back still puts the newest entries under today.
    assert_eq!(group(day(13, 11, 2026)).0, "Heute");
}

#[test]
fn on_a_monday_yesterday_is_still_yesterday_and_the_rest_is_last_week() {
    let today = day(9, 11, 2026);
    assert_eq!(history_group(day(8, 11, 2026), today).0, "Gestern");
    assert_eq!(history_group(day(7, 11, 2026), today).0, "Letzte Woche");
}

#[test]
fn an_entry_shows_only_what_its_heading_leaves_out() {
    let time = day(3, 11, 2026).and_hms_opt(9, 12, 0).unwrap();
    assert_eq!(entry_time(time, Period::Day), "09:12");
    assert_eq!(entry_time(time, Period::Week), "Di. 03.11. 09:12");
    assert_eq!(entry_time(time, Period::Month), "Di. 03.11. 09:12");
}

#[gpui::test]
fn todays_dictations_are_listed_under_heute(cx: &mut TestAppContext) {
    let (shared, _) = with_made_up_data();
    let mut page = Page::open(shared, cx);
    page.click("Verlauf");
    assert!(page.shows("Heute"));
    assert!(page.shows("Unterlagen bis Freitag"));
}

#[gpui::test]
fn older_months_start_folded_open_for_a_search_and_folding_drops_the_choice(
    cx: &mut TestAppContext,
) {
    let shared = crate::app::shared_for_tests(&temp_dir());
    {
        let store = shared.store();
        store.add_history("Neu von heute", 1.0, 0.1, "NPU").unwrap();
        store.add_history("Alter Eintrag", 1.0, 0.1, "NPU").unwrap();
        let old = store.history("Alter", 1).unwrap()[0].id;
        let long_ago = chrono::Local::now() - chrono::Days::new(90);
        store.backdate_history_for_test(old, long_ago.timestamp() as f64);
    }
    let mut page = Page::open(shared, cx);
    assert!(page.shows("Neu von heute"));
    assert!(!page.shows("Alter Eintrag"));

    // A search opens every group, so what it found can be seen.
    let search = page.controls("input")[0].clone();
    page.type_into(&search, "Alter");
    assert!(page.shows("Alter Eintrag"));

    // Chosen, then folded away: nothing is left to copy or delete.
    let entry = drawn_controls()
        .into_iter()
        .find(|control| control.label.contains("Alter Eintrag"))
        .unwrap();
    page.click_control(&entry);
    assert!(page.state(|main| main.selected_entry.is_some()));
    let long_ago = chrono::Local::now() - chrono::Days::new(90);
    let (month, _) = history_group(long_ago.date_naive(), chrono::Local::now().date_naive());
    page.click(&month);
    assert!(page.state(|main| main.selected_entry.is_none()));
    assert!(page.disabled("Kopieren"));
}

/// Made-up data for looking at the pages.
fn with_made_up_data() -> (Arc<Shared>, i64) {
    let shared = crate::app::shared_for_tests(&temp_dir());
    let id = {
        let mut store = shared.store();
        store
            .add_history(
                "Bitte schick mir die Unterlagen bis Freitag.",
                3.0,
                0.4,
                "NPU",
            )
            .unwrap();
        store
            .add_history(
                "Der Termin ist auf Mittwoch verschoben worden.",
                4.0,
                0.4,
                "NPU",
            )
            .unwrap();
        store.set_word("ki wi", "Kiwi").unwrap();
        let older = store
            .create_meeting("Planung Webseite", "done", None, None)
            .unwrap();
        store
            .set_summary(
                older,
                "## Aufgaben\n- Jan: Texte liefern, bis Montag",
                false,
            )
            .unwrap();
        let id = store
            .create_meeting("Runde zum Angebot", "done", None, None)
            .unwrap();
        let said = |start: f64, speaker: &str, text: &str| Utterance {
            start,
            end: start + 4.0,
            speaker: speaker.to_string(),
            text: text.to_string(),
        };
        store
            .finish_meeting(
                id,
                &[
                    said(
                        2.0,
                        "1",
                        "Das Angebot geht diese Woche raus, wenn die Zahlen stimmen.",
                    ),
                    said(
                        9.0,
                        "2",
                        "Ich prüfe die Zahlen bis Freitag und schicke sie dir.",
                    ),
                    said(13.0, UNASSIGNED, "Ja."),
                    said(
                        15.0,
                        "3",
                        "Dann brauche ich noch den Raum für die Vorstellung.",
                    ),
                    said(21.0, "4", "Den kann ich buchen."),
                    said(26.0, "5", "Und wer schreibt die Einladung?"),
                    said(31.0, "6", "Das übernehme ich."),
                    said(36.0, "7", "Gut, dann sind wir für heute durch."),
                    said(41.0, "8", "Danke euch."),
                ],
            )
            .unwrap();
        store
            .set_summary(
                id,
                "## Zusammenfassung\nDas Angebot geht diese Woche raus.\n\n## Beschlüsse\n- Das Angebot bleibt bei 78.800 Euro.\n\n## Aufgaben\n- Mira: Zahlen prüfen, bis Freitag\n- Tobias: Raum buchen\n\n## Offene Fragen\n- Keine",
                false,
            )
            .unwrap();
        store
            .add_task("Clara", "Einladung schreiben", "bis Mittwoch")
            .unwrap();
        let voice = |speaker: &str, print: Vec<f32>| crate::meetings::VoicePrint {
            speaker: speaker.to_string(),
            seconds: 150.0,
            print,
        };
        store
            .set_meeting_voices(
                older,
                "eres2net",
                &[voice("1", vec![1.0, 0.0]), voice("2", vec![0.0, 1.0])],
            )
            .unwrap();
        store.remember_voice(older, "1", "Mira").unwrap();
        store.remember_voice(older, "2", "Tobias").unwrap();
        id
    };
    let directory = shared.meeting_dir(id);
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("mic.enc"), b"x").unwrap();
    (shared, id)
}

#[gpui::test]
fn models_show_whether_they_are_here_or_how_far_along_they_are(cx: &mut TestAppContext) {
    use crate::models::manifest::{EMBEDDING, SEGMENTATION};
    let shared = crate::app::shared_for_tests(&temp_dir());
    // Files of the right size count as here, so the speaker models need no network.
    let speaker = find_speaker_model("");
    for (set, name) in [
        (&SEGMENTATION, crate::models::SEGMENTATION_FILE),
        (&EMBEDDING, speaker.file),
    ] {
        let folder = shared
            .models_dir
            .join(set.repo.replace('/', "--"))
            .join(set.revision);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::File::create(folder.join(name))
            .unwrap()
            .set_len(set.size(name))
            .unwrap();
    }
    shared.ui_state().downloads.insert(
        ModelPack::Whisper,
        "Whisper turbo wird heruntergeladen: 40 %".to_string(),
    );
    let mut page = Page::open(Arc::clone(&shared), cx);
    page.click("Einstellungen");
    page.click("Modelle");
    // Others can be here too, from an earlier version's cache on this computer.
    assert!(page.shows("Heruntergeladen."));
    assert!(page.shows("40 %"));
    assert!(ModelPack::Speakers.is_present(&shared.models_dir, speaker, false));
}

#[test]
fn sizes_read_as_megabytes_then_gigabytes() {
    assert_eq!(size_text(32_478_176), "33 MB");
    assert_eq!(size_text(672_526_052), "673 MB");
    assert_eq!(size_text(4_749_393_296), "4,7 GB");
    let speaker = find_speaker_model("");
    assert_eq!(ModelPack::Parakeet.size(speaker, false), 672_526_052);
    assert_eq!(ModelPack::Parakeet.size(speaker, true), 3_149_789_233);
    assert_eq!(ModelPack::Language.size(speaker, false), 4_749_393_296);
}

/// Draws the pages to image files, through real windows that open off the screen, for looking at
/// them. Uses made-up data in a folder of its own, never the real data.
#[test]
#[ignore = "writes images of the pages to LOKALSCHRIFT_RENDER_DIR, and needs a graphics adapter"]
fn draw_the_pages() {
    super::screenshots::draw_the_pages(with_made_up_data);
}
