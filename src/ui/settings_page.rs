//! The Settings page, one section at a time.

use super::*;
use crate::app::{MODEL_PACKS, ModelPack, download_models};
use crate::models::SpeakerModel;

/// One part of Settings at a time, so that the page doesn't ask for everything at once.
#[derive(PartialEq, Clone, Copy, Debug)]
pub(super) enum SettingsSection {
    Dictation,
    Meetings,
    Speakers,
    Summaries,
    Models,
    General,
    Backup,
    About,
}

pub(super) const SETTINGS_SECTIONS: [(SettingsSection, &str); 8] = [
    (SettingsSection::Dictation, "Diktat"),
    (SettingsSection::Meetings, "Meetings"),
    (SettingsSection::Speakers, "Sprecher"),
    (SettingsSection::Summaries, "Zusammenfassungen"),
    (SettingsSection::Models, "Modelle"),
    (SettingsSection::General, "Allgemein"),
    (SettingsSection::Backup, "Sicherung"),
    (SettingsSection::About, "Über Lokalschrift"),
];
const SETTINGS_LIST_WIDTH: f32 = 150.0;
/// The column of row names, wide enough for the longest on one line.
const ROW_NAME_WIDTH: f32 = 130.0;

/// What decides which models count as here: the generation, the speaker model and the NPU.
pub(super) type ModelsKey = (u64, &'static str, bool);

/// What a model is for, as Settings shows it under its name.
fn pack_purpose(pack: ModelPack, speaker: &str, npu: bool) -> String {
    match pack {
        ModelPack::Parakeet if npu => {
            "Spracherkennung, die Standardwahl, mit der Fassung für die NPU.".to_string()
        }
        ModelPack::Parakeet => "Spracherkennung, die Standardwahl.".to_string(),
        ModelPack::Whisper => {
            "Spracherkennung, genauer, aber etwa sechsmal so langsam.".to_string()
        }
        ModelPack::Speakers => format!("Trennt Sprecher in Meetings, mit {speaker}."),
        ModelPack::Language => {
            "Für Zusammenfassungen und das Umformulieren auf diesem Computer.".to_string()
        }
    }
}

/// The language model's download, as the dialogs that ask for it say it.
pub(super) fn language_model_size() -> String {
    size_text(ModelPack::Language.size(find_speaker_model(""), false))
}

/// A download's size the way people read it: 32 MB, 0,7 GB.
pub(super) fn size_text(bytes: u64) -> String {
    if bytes < 1_000_000_000 {
        format!("{} MB", bytes.div_ceil(1_000_000))
    } else {
        format!("{:.1} GB", bytes as f64 / 1e9).replace('.', ",")
    }
}

/// Settings as a grid: a row's name, level with the top of a row that can be many lines tall, and
/// its controls beside it. Rows stand well apart.
fn settings_grid(rows: Vec<(&'static str, AnyElement)>, t: &Tokens) -> AnyElement {
    column()
        .gap(px(GROUP_GAP))
        .children(rows.into_iter().map(|(name, controls)| {
            row()
                .items_start()
                .gap(px(look::GRID_COLUMN_GAP))
                .child(
                    div()
                        .w(px(ROW_NAME_WIDTH))
                        .flex_none()
                        .whitespace_nowrap()
                        .child(text(name, t.text)),
                )
                // A column, so a drop-down alone in a row keeps the width of its label rather than
                // stretching across.
                .child(div().flex_1().min_w_0().flex().flex_col().child(controls))
        }))
        .into_any_element()
}

impl MainWindow {
    /// Apply the setting to the window and the indicators, and say so if Windows won't, as the screen
    /// may then be shared.
    pub(super) fn apply_protection(&mut self) {
        crate::shell::send(crate::shell::Command::Protect(self.protect));
        let applied = match main_window(&self.shared) {
            Some(window) => crate::protect::set_protected(window, self.protect),
            None => Err(anyhow::anyhow!(
                "Lokalschrift konnte sein eigenes Fenster nicht finden."
            )),
        };
        if let Err(error) = applied {
            crate::log::warn(&format!("couldn't change the window's protection: {error}"));
            self.problem = Some(format!("Sichtschutz: {error}"));
        }
    }

    fn protection_settings(&self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        column()
            .child(
                checkbox(
                    "Fenster und Einblendungen beim Bildschirmteilen und in Screenshots ausblenden",
                    self.protect,
                    t,
                    cx.listener(|this, wanted: &bool, _, cx| {
                        if set_protects_window(&this.shared.store(), *wanted).is_ok() {
                            this.protect = *wanted;
                            this.apply_protection();
                        } else {
                            this.problem =
                                Some("Diese Auswahl konnte nicht gespeichert werden.".to_string());
                        }
                        cx.notify();
                    }),
                )
                .tooltip(hint(
                    "Andere in einem Anruf sehen weder dieses Fenster noch die Diktier-Einblendung, die Aufnahmeanzeige oder die Frage, ob ein Meeting aufgenommen werden soll. Deine eigenen Screenshots zeigen sie auch nicht. Eine Kamera, die auf den Bildschirm zeigt, sieht sie weiterhin.",
                )),
            )
            .child(text(
                "Windows-Benachrichtigungen und die Dateidialoge bleiben sichtbar.",
                t.text,
            ))
            .into_any_element()
    }

    fn start_settings(&self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        column()
            .child(
                checkbox(
                    "Lokalschrift bei der Windows-Anmeldung starten",
                    self.starts_with_windows,
                    t,
                    cx.listener(|this, wanted: &bool, _, cx| {
                        if let Err(error) = crate::autostart::set_enabled(*wanted) {
                            this.problem = Some(error.to_string());
                        }
                        // What Windows now has, as a failed save may have done part of it.
                        this.starts_with_windows = crate::autostart::is_enabled();
                        cx.notify();
                    }),
                )
                .tooltip(hint(
                    "Lokalschrift startet dann im Infobereich, ohne Fenster, und lädt seine Modelle im Hintergrund.",
                )),
            )
            .when(!crate::autostart::is_in_protected_folder(), |column| {
                column.child(
                    div()
                        .id("not-installed")
                        .child(text(
                            "Diese Kopie liegt nicht unter „Programme“. Nutze besser zuerst das Installationsprogramm.",
                            t.text,
                        ))
                        .tooltip(hint(
                            "Andere Programme könnten daneben Dateien ablegen, die dann bei jeder Anmeldung geladen werden.",
                        )),
                )
            })
            .into_any_element()
    }

    pub(super) fn set_recognize(&mut self, on: bool) {
        // The setting decides what happens, so the screen mustn't say otherwise if it's not saved.
        if set_recognizes_voices(&self.shared.store(), on).is_ok() {
            self.recognize = on;
            self.stale = true;
        } else {
            self.problem = Some("Diese Auswahl konnte nicht gespeichert werden.".to_string());
        }
    }

    fn voice_settings(&self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        column()
            .child(
                checkbox(
                    "Stimmen in späteren Meetings wiedererkennen",
                    self.recognize,
                    t,
                    cx.listener(|this, wanted: &bool, _, cx| {
                        if *wanted {
                            this.confirm = Some(Confirm::RecognizeVoices);
                        } else {
                            this.set_recognize(false);
                        }
                        cx.notify();
                    }),
                )
                .tooltip(hint(
                    "Wenn du einen Sprecher benennst, merkt sich Lokalschrift seine Stimme und schlägt den Namen in späteren Meetings zur Bestätigung vor. Erkannt werden nur Meetings, die verarbeitet wurden, während dies an war, und nur mit derselben Art, Stimmen zu unterscheiden.",
                )),
            )
            .child(text(
                "Bleibt verschlüsselt auf diesem Computer, und Namen schlägt Lokalschrift nur vor. Solange dies an ist, bleibt von allen Personen ein Stimmabdruck beim Meeting.",
                t.text,
            ))
            .into_any_element()
    }

    /// The people whose voice Lokalschrift remembers.
    fn speakers_section(&self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let intro = if self.known_voices.is_empty() {
            "Noch keine. Sprecher kommen hinzu, wenn du sie im Meeting benennst, während „Stimmen in späteren Meetings wiedererkennen“ unter Meetings an ist."
        } else if self.recognize {
            "Ihre Namen schlägt Lokalschrift in späteren Meetings vor."
        } else {
            "Das Wiedererkennen ist aus. Die Stimmen bleiben gespeichert, bis du sie vergisst."
        };
        let mut voices = div()
            .grid()
            .grid_cols(4)
            .gap_x(px(look::GRID_COLUMN_GAP))
            .gap_y(px(LINE_GAP))
            .items_center();
        for voice in self.known_voices.clone() {
            let (id, name) = (voice.id, voice.name.clone());
            voices = voices
                .child(strong(voice.name.clone(), t))
                .child(text(
                    format!("{} Sprache", format_time(voice.seconds)),
                    t.text,
                ))
                .child(text(find_speaker_model(&voice.model).label, t.text))
                .child(row().child(button(
                    "Vergessen",
                    true,
                    t,
                    self.act(cx, move |this, _, _| {
                        this.confirm = Some(Confirm::DeleteVoice(id, name.clone()));
                    }),
                )));
        }
        let section = column()
            .child(text(intro, t.text))
            .child(div().pt(px(LINE_GAP)).child(voices));
        // With recognizing off, the line at the top says all there is to say.
        if !self.recognize || self.names_without_voice.is_empty() {
            return section.into_any_element();
        }
        let mut missing_names = div()
            .grid()
            .grid_cols(3)
            .gap_x(px(look::GRID_COLUMN_GAP))
            .gap_y(px(LINE_GAP));
        for missing in &self.names_without_voice {
            missing_names = missing_names
                .child(strong(missing.name.clone(), t))
                .child(text(missing.meeting.clone(), t.text))
                .child(text(
                    match missing.seconds {
                        Some(seconds) if seconds < 1.0 => "Nur kurze Einwürfe".to_string(),
                        Some(seconds) if seconds < MIN_SECONDS_TO_RECOGNIZE => {
                            format!("Nur {} Sekunden Sprache", seconds.round())
                        }
                        Some(_) => "Noch nicht gemerkt".to_string(),
                        None => "Kein Stimmabdruck".to_string(),
                    },
                    t.text,
                ));
        }
        section
            .child(div().pt(px(GROUP_GAP - LINE_GAP)).child(strong("Benannt, aber nicht gemerkt", t)))
            .child(text(
                "Diese Namen schlägt Lokalschrift nicht vor. Benenne die Personen dafür in einem neuen Meeting.",
                t.text,
            ))
            .child(div().pt(px(LINE_GAP)).child(missing_names))
            .into_any_element()
    }

    fn talk_mode_settings(&self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        const MODES: [(TalkMode, &str); 2] = [
            (TalkMode::Hold, "Taste beim Sprechen halten"),
            (
                TalkMode::Toggle,
                "Einmal drücken zum Starten, nochmal zum Beenden",
            ),
        ];
        let chosen = MODES
            .iter()
            .find(|(option, _)| *option == self.talk)
            .map_or("", |(_, label)| label);
        let options = MODES
            .iter()
            .map(|(mode, label)| (label.to_string(), *mode == self.talk))
            .collect();
        column()
            .child(self.dropdown(
                Menu::TalkMode,
                chosen,
                options,
                None,
                t,
                cx,
                |this, index| {
                    let mode = MODES[index].0;
                    if mode != this.talk {
                        this.talk = mode;
                        this.send(Event::SetTalkMode(mode));
                    }
                },
            ))
            .child(text(
                match self.talk {
                    TalkMode::Hold => "Escape oder jede andere Taste verwirft die Aufnahme.",
                    TalkMode::Toggle => {
                        "Escape verwirft die Aufnahme. Nach 10 Minuten endet sie von selbst."
                    }
                },
                t.text,
            ))
            .into_any_element()
    }

    fn clipboard_settings(&self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        const CLIPBOARD: [(AfterPaste, &str); 3] = [
            (AfterPaste::Previous, "Vorherigen Inhalt wiederherstellen"),
            (AfterPaste::Dictated, "Diktierten Text behalten"),
            (AfterPaste::Nothing, "Zwischenablage leer lassen"),
        ];
        let chosen = CLIPBOARD
            .iter()
            .find(|(option, _)| *option == self.clipboard)
            .map_or("", |(_, label)| label);
        let options = CLIPBOARD
            .iter()
            .map(|(choice, label)| (label.to_string(), *choice == self.clipboard))
            .collect();
        column()
            .child(self.dropdown(Menu::AfterPaste, chosen, options, None, t, cx, |this, index| {
                let choice = CLIPBOARD[index].0;
                if choice == this.clipboard {
                    return;
                }
                if set_after_paste(&this.shared.store(), choice).is_ok() {
                    this.clipboard = choice;
                } else {
                    this.problem =
                        Some("Diese Auswahl konnte nicht gespeichert werden.".to_string());
                }
            }))
            .when(self.clipboard == AfterPaste::Dictated, |column| {
                column.child(text(
                    "Andere Programme können diktierten Text lesen, solange er in der Zwischenablage liegt.",
                    t.text,
                ))
            })
            .into_any_element()
    }

    pub(super) fn set_polish(&mut self, polish: bool) {
        // The setting decides what happens, so the screen mustn't say otherwise if it's not saved.
        if set_polishes_dictation(&self.shared.store(), polish).is_ok() {
            self.polish = polish;
            self.send(Event::PolishChanged);
        } else {
            self.problem = Some("Diese Auswahl konnte nicht gespeichert werden.".to_string());
        }
    }

    fn polish_settings(&self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        column()
            .child(
                checkbox(
                    "Diktat flüssiger formulieren",
                    self.polish,
                    t,
                    cx.listener(|this, wanted: &bool, _, cx| {
                        if *wanted && !this.shared.language_model_ready() {
                            this.confirm = Some(Confirm::DownloadForRewriting);
                        } else {
                            this.set_polish(*wanted);
                        }
                        cx.notify();
                    }),
                )
                .tooltip(hint(
                    "Das Sprachmodell bleibt im Speicher (mehrere GB). Was du gesagt hast, bleibt im Verlauf. Wechselst du in der Zeit das Fenster, wird der Text nicht eingefügt.",
                )),
            )
            .child(text(
                "Läuft auf diesem Computer, dauert einige Sekunden länger und kann den Sinn verändern.",
                t.text,
            ))
            .into_any_element()
    }

    fn summary_settings(
        &mut self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        const CHOICES: [(SummaryEngine, &str); 3] = [
            (SummaryEngine::Here, "Auf diesem Computer"),
            (SummaryEngine::Server, "Lokaler Server (LiteLLM, LightLLM…)"),
            (SummaryEngine::Claude, "Claude (sendet das Transkript)"),
        ];
        let chosen = CHOICES
            .iter()
            .find(|choice| choice.0 == self.engine)
            .map_or("", |choice| choice.1);
        let options = CHOICES
            .iter()
            .map(|(engine, label)| (label.to_string(), *engine == self.engine))
            .collect();
        let choice = self.dropdown(
            Menu::SummaryEngine,
            chosen,
            options,
            None,
            t,
            cx,
            |this, index| {
                match CHOICES[index].0 {
                    engine if engine == this.engine => {}
                    // Saved only once the dialog is answered.
                    SummaryEngine::Claude => this.confirm = Some(Confirm::UseClaude),
                    // The setting decides what happens, so the screen mustn't say otherwise if it's not
                    // saved.
                    engine => match set_summary_engine(&this.shared.store(), engine) {
                        Ok(()) => this.engine = engine,
                        Err(_) => {
                            this.problem =
                                Some("Diese Auswahl konnte nicht gespeichert werden.".to_string())
                        }
                    },
                }
            },
        );
        let below = match self.engine {
            SummaryEngine::Here => text("Nichts verlässt diesen Computer.", t.text).into_any_element(),
            SummaryEngine::Claude => text(
                "Beim Zusammenfassen gehen Transkripte und Sprechernamen über dein Claude-Code-Konto an Anthropic.",
                t.text,
            )
            .into_any_element(),
            SummaryEngine::Server => self.server_settings(t, window, cx),
        };
        column().child(choice).child(below).into_any_element()
    }

    fn server_settings(
        &mut self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let url = field(
            self,
            FieldId::ServerUrl,
            FieldLook::new("").width(320.0),
            t,
            window,
            cx,
        );
        let model = field(
            self,
            FieldId::ServerModel,
            FieldLook::new("").width(320.0),
            t,
            window,
            cx,
        );
        let key = field(
            self,
            FieldId::ServerKey,
            FieldLook::new("").width(320.0).masked(),
            t,
            window,
            cx,
        );
        column()
            .child(look::labeled(
                vec![
                    ("Adresse", url),
                    ("Modell", model),
                    ("Schlüssel, falls nötig", key),
                ],
                150.0,
                t,
            ))
            .child(text(
                "Es wird nur ein Server auf diesem Computer angenommen. Was er danach tut, sieht Lokalschrift nicht: Ein LiteLLM-Proxy kann das Transkript an einen Cloud-Anbieter weitergeben, prüfe also, wie deiner eingerichtet ist.",
                t.text,
            ))
            .into_any_element()
    }

    pub(super) fn settings_page(
        &mut self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let sections = column()
            .gap(px(2.0))
            .children(SETTINGS_SECTIONS.map(|(section, label)| {
                selectable(
                    label,
                    self.settings_section == section,
                    t,
                    self.act(cx, move |this, _, _| this.settings_section = section),
                )
            }));
        let shown = match self.settings_section {
            SettingsSection::Dictation => self.dictation_section(t, cx),
            SettingsSection::Meetings => self.meetings_section(t, cx),
            SettingsSection::Speakers => self.speakers_section(t, cx),
            SettingsSection::Summaries => self.summary_settings(t, window, cx),
            SettingsSection::Models => self.models_section(t, cx),
            SettingsSection::General => self.general_section(t, cx),
            SettingsSection::Backup => self.backup_section(t, window, cx),
            SettingsSection::About => self.about_section(t, cx),
        };
        row()
            .size_full()
            .items_start()
            .gap(px(LINE_GAP))
            .child(div().w(px(SETTINGS_LIST_WIDTH)).flex_none().child(sections))
            .child(div().px(px(LINE_GAP)).h_full().child(vertical_separator(t)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(scroll_area("settings", vec![shown])),
            )
            .into_any_element()
    }

    fn dictation_section(&self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let speech = column()
            .child(
                self.dropdown(
                    Menu::SpeechModel,
                    find_speech_model(self.speech_model).label,
                    SPEECH_MODELS
                        .iter()
                        .map(|model| (model.label.to_string(), model.key == self.speech_model))
                        .collect(),
                    Some("Gilt für Diktate und für Meetings, die ab jetzt verarbeitet werden."),
                    t,
                    cx,
                    |this, index| {
                        let key = SPEECH_MODELS[index].key;
                        if key == this.speech_model {
                            return;
                        }
                        if choose_speech_model(&this.shared.store(), key).is_ok() {
                            this.speech_model = key;
                            this.send(Event::SpeechModelChanged);
                        } else {
                            this.problem =
                                Some("Diese Auswahl konnte nicht gespeichert werden.".to_string());
                        }
                    },
                ),
            )
            .child(text(find_speech_model(self.speech_model).note, t.text))
            .into_any_element();
        let hotkey = self.dropdown(
            Menu::Hotkey,
            hotkey_label(&self.hotkey),
            HOTKEYS
                .iter()
                .map(|(name, _)| (hotkey_label(name).to_string(), *name == self.hotkey))
                .collect(),
            None,
            t,
            cx,
            |this, index| {
                let name = HOTKEYS[index].0.to_string();
                if name != this.hotkey {
                    this.hotkey = name.clone();
                    this.send(Event::SetHotkey(name));
                }
            },
        );
        settings_grid(
            vec![
                ("Spracherkennung", speech),
                ("Sprechtaste", hotkey),
                ("Bedienung", self.talk_mode_settings(t, cx)),
                ("Zwischenablage", self.clipboard_settings(t, cx)),
                ("Umformulieren", self.polish_settings(t, cx)),
            ],
            t,
        )
    }

    fn meetings_section(&self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let offer = checkbox(
            "Aufnahme anbieten, wenn ein Teams-Meeting beginnt",
            self.offer_recording,
            t,
            cx.listener(|this, wanted: &bool, _, cx| {
                this.offer_recording = *wanted;
                let _ = set_offers_recording(&this.shared.store(), *wanted);
                if !*wanted {
                    // A question already up goes too, so Right Ctrl is the dictation key's again.
                    crate::shell::send(crate::shell::Command::EndOffer(
                        crate::shell::OfferEnd::Withdrawn,
                    ));
                }
                cx.notify();
            }),
        )
        .into_any_element();
        let mute = checkbox(
            "Mikrofon nicht aufnehmen, während du in Teams stummgeschaltet bist",
            self.follow_teams_mute,
            t,
            cx.listener(|this, wanted: &bool, _, cx| {
                this.follow_teams_mute = *wanted;
                let _ = settings::set_follows_teams_mute(&this.shared.store(), *wanted);
                this.send(Event::FollowTeamsMuteChanged);
                cx.notify();
            }),
        )
        .tooltip(hint(
            "Lokalschrift liest dazu den Stummschalter im Meeting-Fenster von Teams, ohne etwas daran zu ändern. Findet es ihn nicht, etwa nach einem Teams-Update, nimmt es dein Mikrofon weiter auf. Die Aufnahmeanzeige zeigt „In Teams stumm“, solange es greift.",
        ))
        .into_any_element();
        let audio = checkbox(
            "Meeting-Audio nach dem Transkribieren behalten",
            self.keep_audio,
            t,
            cx.listener(|this, wanted: &bool, _, cx| {
                this.keep_audio = *wanted;
                let _ = settings::set_keeps_meeting_audio(&this.shared.store(), *wanted);
                cx.notify();
            }),
        )
        .into_any_element();
        let written_first = column()
            .child(
                checkbox(
                    "Erst schreiben, dann den Sprechern zuordnen (Test)",
                    self.phrases_first,
                    t,
                    cx.listener(|this, wanted: &bool, _, cx| {
                        // The setting decides what happens, so the box mustn't say otherwise.
                        if settings::set_writes_phrases_first(&this.shared.store(), *wanted).is_ok() {
                            this.phrases_first = *wanted;
                        } else {
                            this.problem =
                                Some("Diese Auswahl konnte nicht gespeichert werden.".to_string());
                        }
                        cx.notify();
                    }),
                )
                .tooltip(hint(
                    "Whisper hört dann ganze Sätze über einen Sprecherwechsel hinweg, statt jeden kurzen Abschnitt allein. Danach bekommt jede Phrase den Sprecher, der den größten Teil davon spricht. Sprechen zwei Personen in einer Phrase, steht sie als „Nicht zugeordnet“. Gilt für Meetings, die ab jetzt verarbeitet werden.",
                )),
            )
            .when(self.speech_model != "whisper", |column| {
                column.child(text(
                    "Wirkt nur, wenn unter Diktat Whisper die Spracherkennung ist.",
                    t.text,
                ))
            })
            .into_any_element();
        let speakers = column()
            .child(self.dropdown(
                Menu::SpeakerModel,
                find_speaker_model(self.speaker_model).label,
                SPEAKER_MODELS
                    .iter()
                    .map(|model| (model.label.to_string(), model.key == self.speaker_model))
                    .collect(),
                Some("Gilt für Meetings, die ab jetzt verarbeitet werden. Fertige bleiben, wie sie sind."),
                t,
                cx,
                |this, index| {
                    let key = SPEAKER_MODELS[index].key;
                    if key != this.speaker_model {
                        this.speaker_model = key;
                        let _ = choose_speaker_model(&this.shared.store(), key);
                    }
                },
            ))
            .child(text(find_speaker_model(self.speaker_model).note, t.text))
            .into_any_element();
        settings_grid(
            vec![
                ("Aufnahme", offer),
                ("Stummschalten", mute),
                ("Audio", audio),
                ("Transkript", written_first),
                ("Sprecher trennen", speakers),
                ("Stimmen", self.voice_settings(t, cx)),
            ],
            t,
        )
    }

    fn models_section(&mut self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let speaker = find_speaker_model(self.speaker_model);
        let (running, notes, npu) = {
            let state = self.shared.ui_state();
            (
                state.downloads.clone(),
                state.download_notes.clone(),
                state.uses_npu,
            )
        };
        let present = self.models_here(speaker, npu).to_vec();
        let missing: Vec<ModelPack> = MODEL_PACKS
            .into_iter()
            .filter(|pack| !running.contains_key(pack) && !present.contains(pack))
            .collect();
        let rows = MODEL_PACKS
            .into_iter()
            .map(|pack| {
                let state = if let Some(progress) = running.get(&pack) {
                    text(progress.clone(), t.text).into_any_element()
                } else if !missing.contains(&pack) {
                    text("Heruntergeladen.", t.text).into_any_element()
                } else {
                    row()
                        .child(button(
                            &format!("Herunterladen, {}", size_text(pack.size(speaker, npu))),
                            true,
                            t,
                            self.act(cx, move |this, _, _| download_models(&this.shared, &[pack])),
                        ))
                        .into_any_element()
                };
                let controls = column()
                    .child(text(pack_purpose(pack, speaker.label, npu), t.text))
                    .child(state)
                    .when_some(notes.get(&pack), |column, note| {
                        column.child(text(note.clone(), t.text))
                    })
                    .into_any_element();
                (pack.label(), controls)
            })
            .collect();
        let all = (missing.len() > 1).then(|| {
            let total: u64 = missing.iter().map(|pack| pack.size(speaker, npu)).sum();
            row().pt(px(GROUP_GAP - LINE_GAP)).child(button(
                &format!("Alle herunterladen, {}", size_text(total)),
                true,
                t,
                self.act(cx, move |this, _, _| {
                    download_models(&this.shared, &missing)
                }),
            ))
        });
        column()
            .child(text(
                "Lokalschrift lädt jedes Modell beim ersten Gebrauch herunter. Hier holst du sie vorher, etwa solange du noch im Netz bist.",
                t.text,
            ))
            .child(div().pt(px(GROUP_GAP - LINE_GAP)).child(settings_grid(rows, t)))
            .children(all)
            .into_any_element()
    }

    /// The models that are here, looked up again only once something has changed, as that means
    /// looking at dozens of files.
    fn models_here(&mut self, speaker: &'static SpeakerModel, npu: bool) -> &[ModelPack] {
        let generation = self.shared.generation.load(Ordering::Relaxed);
        let key = (generation, speaker.key, npu);
        if self
            .models_here
            .as_ref()
            .is_none_or(|(seen, _)| *seen != key)
        {
            let present = MODEL_PACKS
                .into_iter()
                .filter(|pack| pack.is_present(&self.shared.models_dir, speaker, npu))
                .collect();
            self.models_here = Some((key, present));
        }
        self.models_here
            .as_ref()
            .map_or(&[], |(_, present)| present)
    }

    fn general_section(&self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let device = self.shared.ui_state().device.clone();
        settings_grid(
            vec![
                ("Start", self.start_settings(t, cx)),
                ("Sichtschutz", self.protection_settings(t, cx)),
                ("Modell läuft auf", text(device, t.text).into_any_element()),
            ],
            t,
        )
    }

    fn backup_section(
        &mut self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let recording = self.shared.ui_state().recording_id.is_some();
        let blocked = recording.then_some(
            "Während einer Meeting-Aufnahme lässt sich keine Sicherung wiederherstellen. Beende sie zuerst.",
        );
        let data_dir = self.shared.data_dir.clone();
        let making = backup_page::backup_ui(self, t, window, cx);
        let restoring = backup_page::restore_ui(self, &data_dir, blocked, t, window, cx);
        column()
            .child(heading("Sichern", t))
            .child(making)
            .child(
                div()
                    .pt(px(GROUP_GAP - LINE_GAP))
                    .child(heading("Wiederherstellen", t)),
            )
            .child(restoring)
            .into_any_element()
    }

    fn about_section(&self, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let notices = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("THIRD-PARTY-NOTICES.txt")))
            .filter(|p| p.exists());
        let line =
            |parts: Vec<AnyElement>| wrapping_row().gap_x(px(4.0)).gap_y(px(0.0)).children(parts);
        let words = |w: &str| text(w.to_string(), t.text).into_any_element();
        let to = |label: &str, url: &'static str| web_link(label, url, t).into_any_element();
        column()
            .child(strong(
                concat!("Lokalschrift ", env!("CARGO_PKG_VERSION")),
                t,
            ))
            .child(line(vec![
                words("Lokalschrift steht unter der"),
                to(
                    "Apache-Lizenz 2.0.",
                    "https://www.apache.org/licenses/LICENSE-2.0",
                ),
                words("Die Modelle haben eigene Lizenzen:"),
            ]))
            .child(line(vec![
                words("Spracherkennung:"),
                to(
                    "primeline-parakeet",
                    "https://huggingface.co/primeline/parakeet-primeline",
                ),
                words("unter"),
                to("CC BY 4.0", "https://creativecommons.org/licenses/by/4.0/"),
                words("nach ONNX konvertiert von"),
                to(
                    "OpenVoiceOS",
                    "https://huggingface.co/OpenVoiceOS/primeline-parakeet-onnx",
                ),
                words("und"),
                to(
                    "Whisper large-v3-turbo",
                    "https://huggingface.co/OpenVINO/whisper-large-v3-turbo-int8-ov",
                ),
                words("von OpenAI unter MIT."),
            ]))
            .child(line(vec![
                words("Stimmen unterscheiden:"),
                to("3D-Speaker", "https://github.com/modelscope/3D-Speaker"),
                words("unter Apache 2.0, und"),
                to(
                    "TitaNet Large",
                    "https://huggingface.co/nvidia/speakerverification_en_titanet_large",
                ),
                words("von NVIDIA unter"),
                to("CC BY 4.0.", "https://creativecommons.org/licenses/by/4.0/"),
            ]))
            .child(line(vec![
                words("Zusammenfassungen:"),
                to(
                    "Qwen3-8B",
                    "https://huggingface.co/OpenVINO/Qwen3-8B-int4-cw-ov",
                ),
                words("unter Apache 2.0."),
            ]))
            .when_some(notices, |column, path| {
                column.child(row().pt(px(LINE_GAP)).child(button(
                    "Open-Source-Lizenzen",
                    true,
                    t,
                    self.act(cx, move |_, _, _| {
                        let _ = std::process::Command::new("notepad.exe").arg(&path).spawn();
                    }),
                )))
            })
            .into_any_element()
    }
}
