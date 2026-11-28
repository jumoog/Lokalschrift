//! The Meetings page: the list, and a meeting's transcript, speakers and summary.

use super::*;
use gpui::{HighlightStyle, StyledText};

/// What became of a voice when its speaker was named. `outcome` is none if recognizing is off.
pub(super) fn voice_note(name: &str, outcome: Option<Remembered>, has_audio: bool) -> String {
    match outcome {
        Some(Remembered::Saved) => {
            format!(
                "Stimme von {name} gemerkt. Lokalschrift schlägt den Namen in anderen Meetings vor."
            )
        }
        None => format!(
            "Stimme von {name} nicht gemerkt: Das Wiedererkennen ist aus. Schalte es in den Einstellungen unter Meetings ein, es gilt dann für Meetings, die danach verarbeitet werden."
        ),
        Some(Remembered::TooLittleSpeech { seconds }) if seconds < 1.0 => format!(
            "Stimme von {name} nicht gemerkt: Hier sind von der Person nur kurze Einwürfe zu hören, keine zusammenhängende Sprache. Nötig sind mindestens {MIN_SECONDS_TO_RECOGNIZE} Sekunden. Benenne sie in einem Meeting, in dem sie mehr sagt."
        ),
        Some(Remembered::TooLittleSpeech { seconds }) => format!(
            "Stimme von {name} nicht gemerkt: Hier spricht die Person nur {} Sekunden zusammenhängend, nötig sind mindestens {}. Benenne sie in einem Meeting, in dem sie mehr sagt.",
            seconds.round(),
            MIN_SECONDS_TO_RECOGNIZE
        ),
        Some(Remembered::NoPrint) if has_audio => format!(
            "Stimme von {name} nicht gemerkt: Dieses Meeting hat keinen Stimmabdruck von der Person, etwa weil das Wiedererkennen beim Verarbeiten aus war. „Sprecher neu trennen“ holt das nach, setzt aber die Namen zurück."
        ),
        Some(Remembered::NoPrint) => format!(
            "Stimme von {name} nicht gemerkt: Dieses Meeting hat keinen Stimmabdruck von der Person, etwa weil das Wiedererkennen beim Verarbeiten aus war. Benenne sie im nächsten Meeting."
        ),
    }
}

/// Why a meeting doesn't suggest anyone, and what can be done about it.
pub(super) fn no_suggestion_text(reason: &NoSuggestion) -> String {
    match reason {
        NoSuggestion::RecognizingOff => {
            "Kein Vorschlag: Das Wiedererkennen ist aus. Du findest es in den Einstellungen unter Meetings."
                .to_string()
        }
        NoSuggestion::NoPrints => {
            "Kein Vorschlag: Dieses Meeting hat keine Stimmabdrücke, etwa weil das Wiedererkennen beim Verarbeiten aus war."
                .to_string()
        }
        NoSuggestion::OtherModel => {
            "Kein Vorschlag: Die gespeicherten Stimmen stammen von einer anderen Art, Sprecher zu trennen. Benenne die Personen hier, dann gibt es sie auch für diese Art."
                .to_string()
        }
        NoSuggestion::TooLittleSpeech => format!(
            "Kein Vorschlag: Hier spricht niemand mindestens {MIN_SECONDS_TO_RECOGNIZE} Sekunden zusammenhängend."
        ),
        NoSuggestion::NotAlike {
            name,
            alike,
            needed,
        } => format!(
            "Kein Vorschlag: Keine Stimme klingt ähnlich genug. Am nächsten kommt {name} mit {}, nötig sind {}.",
            format!("{alike:.2}").replace('.', ","),
            format!("{needed:.2}").replace('.', ","),
        ),
    }
}

/// Who a speaker may be, as Lokalschrift's own sentence, which addresses you as du.
pub(super) fn suggestion_text(
    speaker: &str,
    name: &str,
    names: &HashMap<String, String>,
) -> String {
    if speaker == ME {
        format!("Du klingst wie {name}.")
    } else {
        format!("{} klingt wie {name}.", speaker_label(speaker, names))
    }
}

/// A paragraph of a summary, its bold parts brighter rather than bolder.
fn spans(spans: &[Span], t: &Tokens) -> AnyElement {
    let mut whole = String::new();
    let mut bright = Vec::new();
    for span in spans {
        let start = whole.len();
        whole.push_str(&span.text);
        if span.bold {
            bright.push((
                start..whole.len(),
                HighlightStyle {
                    color: Some(t.strong),
                    ..Default::default()
                },
            ));
        }
    }
    // Noted for tests like any other text.
    let _ = text(whole.clone(), t.reading);
    div()
        .text_color(t.reading)
        .child(StyledText::new(whole).with_highlights(bright))
        .into_any_element()
}

fn show_summary(summary: &str, t: &Tokens) -> Vec<AnyElement> {
    summary_blocks(summary)
        .into_iter()
        .map(|block| match block {
            Block::Heading(words) => div()
                .pt(px(GROUP_GAP - LINE_GAP))
                .child(heading(words, t))
                .into_any_element(),
            Block::Bullet(parts) => row()
                .items_start()
                .gap(px(4.0))
                .child(text("•", t.text))
                .child(div().flex_1().min_w_0().child(spans(&parts, t)))
                .into_any_element(),
            Block::Paragraph(parts) => spans(&parts, t),
        })
        .collect()
}

impl MainWindow {
    pub(super) fn choose_meeting(&mut self, id: i64) {
        self.selected_meeting = Some(id);
        self.speaker = None;
        self.voice_note = None;
        self.player.forget();
        self.playing = None;
        self.correcting = None;
        self.context_menu = None;
        self.stale = true;
    }

    /// Keep a changed title, once the field is left.
    pub(super) fn rename_meeting(&mut self) {
        let Some(meeting) = &self.detail.meeting else {
            return;
        };
        let title = self.title.trim();
        if !title.is_empty() && title != meeting.title {
            let _ = self.shared.store().rename_meeting(meeting.id, title);
            self.stale = true;
        }
    }

    /// Give a speaker a name, which is also what remembers their voice, and say what became of that.
    pub(super) fn name_speaker(&mut self, meeting: i64, speaker: &str, name: &str) {
        let recognize = self.recognize;
        let saved = {
            let mut store = self.shared.store();
            store
                .set_speaker_name(meeting, speaker, name)
                .and_then(|()| {
                    if recognize {
                        store.remember_voice(meeting, speaker, name).map(Some)
                    } else {
                        Ok(None)
                    }
                })
        };
        match saved {
            Ok(outcome) => {
                self.voice_note = Some(voice_note(name, outcome, self.detail.has_audio));
            }
            Err(_) => self.problem = Some("Das konnte nicht gespeichert werden.".to_string()),
        }
        self.stale = true;
    }

    /// Who speakers in this meeting may be, each for the user to confirm or turn down.
    fn voice_suggestions(
        &self,
        meeting: i64,
        t: &Tokens,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut lines = Vec::new();
        // What just happened already says what there is to say.
        if let Some(note) = &self.voice_note {
            lines.push(text(note.clone(), t.text).into_any_element());
        } else if let Some(reason) = &self.detail.no_suggestion {
            lines.push(text(no_suggestion_text(reason), t.quiet).into_any_element());
        }
        for suggestion in self.detail.suggestions.clone() {
            let words = suggestion_text(&suggestion.speaker, &suggestion.name, &self.detail.names);
            let (yes, no) = (suggestion.clone(), suggestion);
            lines.push(
                row()
                    .child(text(words, t.reading))
                    .child(button(
                        "Ja",
                        true,
                        t,
                        self.act(cx, move |this, _, _| {
                            this.name_speaker(meeting, &yes.speaker, &yes.name);
                        }),
                    ))
                    .child(button(
                        "Nein",
                        true,
                        t,
                        self.act(cx, move |this, _, _| {
                            let dismissed = this
                                .shared
                                .store()
                                .dismiss_voice_suggestion(meeting, &no.speaker);
                            if dismissed.is_err() {
                                this.problem =
                                    Some("Das konnte nicht gespeichert werden.".to_string());
                            }
                            this.stale = true;
                        }),
                    ))
                    .into_any_element(),
            );
        }
        lines
    }

    pub(super) fn meetings_list(
        &mut self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (recording, since, muted, teams_muted, people) = {
            let state = self.shared.ui_state();
            (
                state.recording_id,
                state.recording_since,
                state.muted,
                state.teams_muted,
                state.people,
            )
        };
        let label = match since {
            Some(started) => format!(
                "Aufnahme beenden ({})",
                format_time(started.elapsed().as_secs_f64())
            ),
            None => "Meeting aufnehmen".to_string(),
        };
        let controls = wrapping_row()
            .child(button(
                &label,
                true,
                t,
                self.act(cx, |this, _, _| this.send(Event::ToggleMeeting)),
            ))
            .when(since.is_some(), |row| {
                row.child(
                    button(
                        crate::shell::mute_label(muted),
                        true,
                        t,
                        self.act(cx, |this, _, _| this.send(Event::ToggleMute)),
                    )
                    .tooltip(hint(
                        "Nimmt dein Mikrofon aus der Aufnahme, der Systemton läuft weiter. Das wirkt auch, wenn Lokalschrift nicht erkennt, dass du in Teams stummgeschaltet bist.",
                    )),
                )
            })
            .child(button(
                "Datei importieren",
                true,
                t,
                self.act(cx, |this, _, _| {
                    if let Some(path) = rfd::FileDialog::new()
                        .set_title("Aufnahme importieren")
                        .add_filter("Audio oder Video", &EXTENSIONS)
                        .add_filter("Alle Dateien", &["*"])
                        .pick_file()
                    {
                        this.send(Event::Import(path.to_string_lossy().into_owned()));
                    }
                }),
            ));
        let mut options = vec![("Auto".to_string(), people.is_none())];
        options.extend((1..=10).map(|count| (count.to_string(), people == Some(count))));
        let people_choice = row()
            .child(text("Anzahl Sprecher", t.text))
            .child(self.dropdown(
                Menu::People,
                &people.map_or("Auto".to_string(), |n| n.to_string()),
                options,
                None,
                t,
                cx,
                |this, index| {
                    this.shared.ui_state().people = (index > 0).then_some(index as i64);
                },
            ));
        let search = field(
            self,
            FieldId::MeetingSearch,
            FieldLook::new("Meetings durchsuchen"),
            t,
            window,
            cx,
        );
        let entries: Vec<AnyElement> = self
            .meetings
            .iter()
            .map(|meeting| {
                let state = match (meeting.state.as_str(), Some(meeting.id) == recording) {
                    ("recording", _) => " · Aufnahme",
                    ("queued", _) => " · Wartet",
                    ("failed", _) => " · Fehlgeschlagen",
                    _ => "",
                };
                let words = format!("{}\n{}{state}", meeting.title, date(meeting.started_at));
                let id = meeting.id;
                selectable(
                    &words,
                    self.selected_meeting == Some(id),
                    t,
                    self.act(cx, move |this, _, _| this.choose_meeting(id)),
                )
                .into_any_element()
            })
            .collect();
        column()
            .size_full()
            .child(controls)
            .when(since.is_some() && teams_muted && !muted, |column| {
                column.child(text(
                    "Du bist in Teams stummgeschaltet, deshalb wird dein Mikrofon gerade nicht aufgenommen, der Systemton weiterhin.",
                    t.text,
                ))
            })
            .when(since.is_some() && muted, |column| {
                column.child(text(
                    "Dein Mikrofon wird gerade nicht aufgenommen, der Systemton weiterhin.",
                    t.text,
                ))
            })
            .child(people_choice)
            .child(text("Hol vor der Aufnahme die Zustimmung aller ein.", t.text))
            .child(div().pt(px(LINE_GAP)).child(search))
            .child(scroll_area("meetings", entries))
            .into_any_element()
    }

    fn markdown(&self) -> Option<String> {
        let meeting = self.detail.meeting.as_ref()?;
        Some(format_markdown(
            &meeting.title,
            &date(meeting.started_at),
            &self.detail.utterances,
            &self.detail.names,
            self.detail.summary.as_ref().map(|s| s.0.as_str()),
        ))
    }

    pub(super) fn meeting_detail(
        &mut self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(meeting) = self.detail.meeting.clone() else {
            return text(
                "Wähle ein Meeting aus, nimm eines auf oder importiere eine Datei.",
                t.text,
            )
            .into_any_element();
        };
        let title = field(self, FieldId::Title, FieldLook::new(""), t, window, cx);
        let (progress, summary_progress, running, summary_note, is_recording) = {
            let state = self.shared.ui_state();
            (
                state.progress.get(&meeting.id).cloned(),
                state.summary_progress.get(&meeting.id).cloned(),
                state.summarizing.contains(&meeting.id),
                state.summary_notes.get(&meeting.id).cloned(),
                state.recording_id == Some(meeting.id),
            )
        };
        let status = match meeting.state.as_str() {
            "failed" => format!(
                "Fehlgeschlagen: {}",
                meeting.error.clone().unwrap_or_default()
            ),
            "recording" => {
                "Aufnahme läuft. Das Transkript entsteht, wenn du sie beendest.".to_string()
            }
            "queued" => progress.unwrap_or_else(|| "Wartet auf die Verarbeitung…".to_string()),
            _ if self.detail.utterances.is_empty() => {
                "In dieser Aufnahme wurde keine Sprache gefunden.".to_string()
            }
            _ => String::new(),
        };
        let suggestions = self.voice_suggestions(meeting.id, t, cx);
        let views = row()
            .gap(px(4.0))
            .child(selectable(
                "Transkript",
                self.view == MeetingView::Transcript,
                t,
                self.act(cx, |this, _, _| this.view = MeetingView::Transcript),
            ))
            .child(selectable(
                "Zusammenfassung",
                self.view == MeetingView::Summary,
                t,
                self.act(cx, |this, _, _| this.view = MeetingView::Summary),
            ));
        let shown = match self.view {
            MeetingView::Transcript => self.show_transcript(t, cx),
            MeetingView::Summary => self
                .detail
                .summary
                .as_ref()
                .map(|(summary, _)| show_summary(summary, t))
                .unwrap_or_default(),
        };
        let note = (self.view == MeetingView::Summary).then(|| {
            let note = if running {
                summary_progress.unwrap_or_else(|| "Wartet auf die Zusammenfassung…".to_string())
            } else if let Some(note) = summary_note {
                note
            } else {
                match &self.detail.summary {
                    Some((_, true)) => "Transkript oder Sprechernamen haben sich seitdem geändert. Fasse erneut zusammen, um dies zu aktualisieren.".to_string(),
                    Some(_) => "Von einem Sprachmodell geschrieben. Prüfe Namen, Zahlen und Termine anhand des Transkripts.".to_string(),
                    None if self.engine == SummaryEngine::Claude => "Noch keine Zusammenfassung. Beim Zusammenfassen geht dieses Transkript an Claude.".to_string(),
                    None => "Noch keine Zusammenfassung.".to_string(),
                }
            };
            text(note, t.text)
        });

        let naming = self.naming_row(meeting.id, t, window, cx);
        let actions = self.meeting_actions(&meeting, running, is_recording, t, cx);
        column()
            .size_full()
            .child(title)
            .when(!status.is_empty(), |column| {
                column.child(text(status, t.text))
            })
            .children(suggestions)
            .child(views)
            .child(separator(t))
            .child(scroll_area("detail", shown))
            .children(note)
            .child(naming)
            .child(actions)
            .into_any_element()
    }

    /// Choosing a speaker and giving them a name.
    fn naming_row(
        &mut self,
        meeting: i64,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let keys: Vec<String> = {
            let mut seen = Vec::new();
            for u in &self.detail.utterances {
                if !seen.contains(&u.speaker) && u.speaker != UNASSIGNED {
                    seen.push(u.speaker.clone());
                }
            }
            seen
        };
        if self.speaker.as_ref().is_none_or(|s| !keys.contains(s)) {
            self.speaker = keys.first().cloned();
        }
        let chosen = self
            .speaker
            .as_deref()
            .map(|k| speaker_label(k, &self.detail.names))
            .unwrap_or_default();
        let options = keys
            .iter()
            .map(|key| {
                (
                    speaker_label(key, &self.detail.names),
                    self.speaker.as_ref() == Some(key),
                )
            })
            .collect();
        let speakers = self.dropdown(
            Menu::Speaker,
            &chosen,
            options,
            None,
            t,
            cx,
            move |this, index| {
                this.speaker = keys.get(index).cloned();
            },
        );
        let name = field(
            self,
            FieldId::SpeakerName,
            FieldLook::new("Name für diesen Sprecher").width(200.0),
            t,
            window,
            cx,
        );
        let ready = self.speaker.is_some() && !self.speaker_name.trim().is_empty();
        row()
            .child(speakers)
            .child(name)
            .child(button(
                "Umbenennen",
                ready,
                t,
                self.act(cx, move |this, _, _| {
                    if let Some(key) = this.speaker.clone() {
                        let name = this.speaker_name.trim().to_string();
                        this.name_speaker(meeting, &key, &name);
                        this.speaker_name.clear();
                    }
                }),
            ))
            .into_any_element()
    }

    /// What can be done with the meeting, in rows that wrap if a label is long.
    fn meeting_actions(
        &self,
        meeting: &Meeting,
        running: bool,
        is_recording: bool,
        t: &Tokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let done = meeting.state == "done" && !self.detail.utterances.is_empty();
        // Said on the button, as this is the moment the transcript leaves.
        let label = match (self.detail.summary.is_some(), self.engine) {
            (true, SummaryEngine::Claude) => "Erneut mit Claude zusammenfassen",
            (false, SummaryEngine::Claude) => "Mit Claude zusammenfassen",
            (true, SummaryEngine::Server) => "Erneut mit dem Server zusammenfassen",
            (false, SummaryEngine::Server) => "Mit dem Server zusammenfassen",
            (true, SummaryEngine::Here) => "Erneut zusammenfassen",
            (false, SummaryEngine::Here) => "Zusammenfassen",
        };
        let (id, title) = (meeting.id, meeting.title.clone());
        wrapping_row()
            .child(button(
                label,
                done && !running,
                t,
                self.act(cx, move |this, _, _| {
                    this.view = MeetingView::Summary;
                    if this.engine != SummaryEngine::Here || this.shared.language_model_ready() {
                        this.send(Event::Summarize(id));
                    } else {
                        this.confirm = Some(Confirm::Download(id));
                    }
                }),
            ))
            .when(meeting.state == "failed", |row| {
                row.child(button(
                    "Erneut versuchen",
                    true,
                    t,
                    self.act(cx, move |this, _, _| this.send(Event::Retry(id))),
                ))
            })
            .when(meeting.state == "done" && self.detail.has_audio, |row| {
                row.child(button(
                    "Sprecher neu trennen",
                    true,
                    t,
                    self.act(cx, move |this, _, _| this.send(Event::Retry(id))),
                ))
            })
            .child(button(
                "Kopieren",
                true,
                t,
                self.act(cx, |this, _, _| {
                    if let Some(text) = this.markdown()
                        && copy_private(&text).is_err()
                    {
                        this.problem = Some(
                            "Eine andere App blockiert gerade die Zwischenablage.".to_string(),
                        );
                    }
                }),
            ))
            .child(button(
                "Exportieren",
                true,
                t,
                self.act(cx, move |this, _, _| {
                    if let Some(text) = this.markdown()
                        && let Some(path) = rfd::FileDialog::new()
                            .set_title("Transkript exportieren")
                            .set_file_name(format!("{}.md", safe_file_name(&title)))
                            .add_filter("Markdown", &["md"])
                            .save_file()
                        && let Err(error) = std::fs::write(&path, text)
                    {
                        this.problem = Some(format!(
                            "Das Transkript konnte nicht gespeichert werden: {error}"
                        ));
                    }
                }),
            ))
            .child(button(
                "Löschen",
                !is_recording,
                t,
                self.act(cx, {
                    let title = meeting.title.clone();
                    move |this, _, _| this.confirm = Some(Confirm::Delete(id, title.clone()))
                }),
            ))
            .into_any_element()
    }

    fn show_transcript(&self, t: &Tokens, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let can_play = self.detail.has_audio;
        let playing = self.playing.filter(|_| self.player.is_playing());
        let mut colors: Vec<&str> = Vec::new();
        let mut parts = Vec::new();
        for (position, utterance) in self.detail.utterances.iter().enumerate() {
            // Unassigned speech is nobody, so it takes no person's place in the colors.
            let index = if utterance.speaker == UNASSIGNED {
                0
            } else {
                colors
                    .iter()
                    .position(|s| *s == utterance.speaker)
                    .unwrap_or_else(|| {
                        colors.push(&utterance.speaker);
                        colors.len() - 1
                    })
            };
            let name = speaker_label(&utterance.speaker, &self.detail.names);
            let header = row()
                .child(if utterance.speaker == UNASSIGNED {
                    // Nobody, so no person's color.
                    text(name, t.quiet)
                } else {
                    text(name, t.speaker(index))
                })
                .child(text(format_time(utterance.start), t.quiet))
                .when(playing == Some(position), |row| {
                    row.child(text("Wird abgespielt", t.quiet))
                });
            let key = control_key("part", &utterance.text, true);
            let said = div()
                .id(gpui::ElementId::Name(key.clone()))
                .tagged(&key)
                .child(text(utterance.text.clone(), t.reading))
                .when(can_play, |part| part.cursor_pointer())
                .tooltip(hint(if can_play {
                    "Klicken zum Abspielen. Rechtsklick, um ein Wort zu korrigieren."
                } else {
                    "Rechtsklick, um ein Wort zu korrigieren."
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        this.context_menu = Some((position, event.position));
                        cx.notify();
                    }),
                )
                .when(can_play, |part| {
                    part.on_click(self.act(cx, move |this, _, _| {
                        this.toggle_playing(position, playing);
                    }))
                });
            parts.push(
                div()
                    .pb(px(LINE_GAP * 2.0))
                    .child(column().gap(px(2.0)).child(header).child(said))
                    .into_any_element(),
            );
        }
        parts
    }

    /// Play a part of the transcript, or stop if it's the one playing.
    fn toggle_playing(&mut self, position: usize, playing: Option<usize>) {
        if playing == Some(position) {
            self.player.stop();
            self.playing = None;
            return;
        }
        let (Some(meeting), Some(utterance)) = (
            self.detail.meeting.as_ref(),
            self.detail.utterances.get(position),
        ) else {
            return;
        };
        self.player.play(
            self.shared.meeting_dir(meeting.id),
            self.shared.keys.audio,
            &utterance.speaker,
            utterance.start,
            utterance.end,
        );
        self.playing = Some(position);
        self.audio_in_memory = true;
    }

    pub(super) fn correction_dialog(
        &mut self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let correcting = self.correcting.as_ref()?;
        let said = self
            .detail
            .utterances
            .get(correcting.part)
            .map(|u| u.text.clone())
            .unwrap_or_default();
        let chosen = correcting.word.clone();
        let add = correcting.add_to_dictionary;
        let ready = !correcting.word.trim().is_empty() && !correcting.replacement.trim().is_empty();
        let words = wrapping_row()
            .gap(px(2.0))
            .children(words_of(&said).into_iter().map(|word| {
                let selected = chosen == word;
                let pick = word.clone();
                selectable(
                    &word,
                    selected,
                    t,
                    self.act(cx, move |this, _, _| {
                        if let Some(correcting) = this.correcting.as_mut() {
                            correcting.word = pick.clone();
                        }
                    }),
                )
            }));
        let wrong = field(
            self,
            FieldId::Wrong,
            FieldLook::new("").width(260.0),
            t,
            window,
            cx,
        );
        let right = field(
            self,
            FieldId::Right,
            FieldLook::new("").width(260.0),
            t,
            window,
            cx,
        );
        let grid = look::labeled(vec![("Falsch", wrong), ("Richtig", right)], 60.0, t);
        let body = column()
            .child(text(
                "Wähle das falsche Wort aus oder tippe es ein, und schreibe dann, wie es richtig heißt.",
                t.text,
            ))
            .child(words)
            .child(grid)
            .child(checkbox(
                "Auch ins Wörterbuch aufnehmen, für alles, was ab jetzt transkribiert wird",
                add,
                t,
                cx.listener(|this, checked: &bool, _, cx| {
                    if let Some(correcting) = this.correcting.as_mut() {
                        correcting.add_to_dictionary = *checked;
                    }
                    cx.notify();
                }),
            ))
            .child(text(
                "Das ändert das Wort überall im Transkript dieses Meetings.",
                t.text,
            ))
            .child(
                row()
                    .child(button(
                        "Korrigieren",
                        ready,
                        t,
                        self.act(cx, |this, _, _| this.apply_correction()),
                    ))
                    .child(button(
                        "Abbrechen",
                        true,
                        t,
                        self.act(cx, |this, _, _| this.correcting = None),
                    )),
            );
        Some(dialog("Wort korrigieren", body.into_any_element(), t))
    }

    fn apply_correction(&mut self) {
        let (Some(correcting), Some(id)) = (
            self.correcting.take(),
            self.detail.meeting.as_ref().map(|m| m.id),
        ) else {
            return;
        };
        let (word, replacement) = (correcting.word.trim(), correcting.replacement.trim());
        let saved = {
            let mut store = self.shared.store();
            store.correct_word(id, word, replacement).and_then(|_| {
                if correcting.add_to_dictionary {
                    store.set_word(word, replacement)
                } else {
                    Ok(())
                }
            })
        };
        if saved.is_err() {
            self.problem = Some("Die Korrektur konnte nicht gespeichert werden.".to_string());
        }
        self.stale = true;
    }
}
