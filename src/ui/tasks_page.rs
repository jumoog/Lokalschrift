//! The Tasks page: what meetings' summaries and the user say is to be done, by meeting.

use super::*;

impl MainWindow {
    /// Go to the meeting a task came from, on what names the task.
    fn show_meeting_of_task(&mut self, id: i64) {
        // A search could be hiding it.
        self.meeting_search.clear();
        self.choose_meeting(id);
        self.view = MeetingView::Summary;
        self.tab = Tab::Meetings;
    }

    /// Reload after changing the list, and say so if the change wasn't saved.
    fn task_changed(&mut self, result: anyhow::Result<()>) {
        if result.is_err() {
            self.problem =
                Some("Die Änderung an der Aufgabe konnte nicht gespeichert werden.".to_string());
        }
        self.stale = true;
    }

    /// Tests see what would be copied, and leave the real clipboard alone.
    #[cfg(test)]
    fn copy_tasks(&mut self, text: String) {
        self.copied = Some(text);
    }

    #[cfg(not(test))]
    fn copy_tasks(&mut self, text: String) {
        if copy_private(&text).is_err() {
            self.problem = Some("Eine andere App blockiert gerade die Zwischenablage.".to_string());
        }
    }

    fn add_task_row(
        &mut self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let who = field(
            self,
            FieldId::NewWho,
            FieldLook::new("Wer").width(120.0),
            t,
            window,
            cx,
        );
        let what = field(
            self,
            FieldId::NewWhat,
            FieldLook::new("Was zu tun ist").width(320.0),
            t,
            window,
            cx,
        );
        let due = field(
            self,
            FieldId::NewDue,
            FieldLook::new("Bis wann").width(120.0),
            t,
            window,
            cx,
        );
        let ready = !self.new_task.what.trim().is_empty();
        row()
            .child(who)
            .child(what)
            .child(due)
            .child(button(
                "Hinzufügen",
                ready,
                t,
                self.act(cx, |this, _, _| {
                    let added = this.shared.store().add_task(
                        this.new_task.who.trim(),
                        this.new_task.what.trim(),
                        this.new_task.due.trim(),
                    );
                    // What was typed stays if it couldn't be saved.
                    if added.is_ok() {
                        this.new_task = TaskDraft::default();
                        // Otherwise a search or a chosen person could hide what was just added.
                        this.task_filter.search.clear();
                        this.task_filter.person = None;
                    }
                    this.task_changed(added.map(|_| ()));
                }),
            ))
            .into_any_element()
    }

    /// The row of a task being changed. Saves or drops the draft when asked to.
    fn edit_task_row(
        &mut self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some((id, draft)) = &self.editing_task else {
            return div().into_any_element();
        };
        let id = *id;
        let ready = !draft.what.trim().is_empty();
        let who = field(
            self,
            FieldId::EditWho,
            FieldLook::new("Wer").width(120.0),
            t,
            window,
            cx,
        );
        let what = field(
            self,
            FieldId::EditWhat,
            FieldLook::new("Was zu tun ist").width(320.0),
            t,
            window,
            cx,
        );
        let due = field(
            self,
            FieldId::EditDue,
            FieldLook::new("Bis wann").width(120.0),
            t,
            window,
            cx,
        );
        wrapping_row()
            .child(who)
            .child(what)
            .child(due)
            .child(button(
                "Speichern",
                ready,
                t,
                self.act(cx, move |this, _, _| {
                    let Some((_, draft)) = &this.editing_task else {
                        return;
                    };
                    let saved = this.shared.store().update_task(
                        id,
                        draft.who.trim(),
                        draft.what.trim(),
                        draft.due.trim(),
                    );
                    // What was typed stays if it couldn't be saved.
                    if saved.is_ok() {
                        this.editing_task = None;
                    }
                    this.task_changed(saved);
                }),
            ))
            .child(button(
                "Abbrechen",
                true,
                t,
                self.act(cx, |this, _, _| this.editing_task = None),
            ))
            .into_any_element()
    }

    fn task_filters(
        &mut self,
        groups: &[TaskGroup],
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let people = people_on_tasks(&self.tasks, self.task_filter.show_done);
        let chosen = match self.task_filter.person.as_deref() {
            None => "Alle".to_string(),
            Some("") => "Ohne Namen".to_string(),
            Some(person) => person.to_string(),
        };
        let current = self.task_filter.person.clone();
        let mut choices: Vec<Option<String>> = vec![None, Some(String::new())];
        choices.extend(people.into_iter().map(Some));
        let options = choices
            .iter()
            .map(|choice| {
                let label = match choice.as_deref() {
                    None => "Alle".to_string(),
                    Some("") => "Ohne Namen".to_string(),
                    Some(person) => person.to_string(),
                };
                (label, *choice == current)
            })
            .collect();
        let search = field(
            self,
            FieldId::TaskSearch,
            FieldLook::new("Aufgaben durchsuchen").width(240.0),
            t,
            window,
            cx,
        );
        let person = self.dropdown(
            Menu::TaskPerson,
            &chosen,
            options,
            None,
            t,
            cx,
            move |this, index| {
                if let Some(choice) = choices.get(index) {
                    this.task_filter.person = choice.clone();
                }
            },
        );
        // In the order it's listed.
        let listed: Vec<Task> = groups
            .iter()
            .flat_map(|group| group.tasks.iter().cloned())
            .collect();
        let show_done = self.task_filter.show_done;
        row()
            .child(search)
            .child(person)
            .child(checkbox(
                "Erledigte anzeigen",
                show_done,
                t,
                cx.listener(|this, checked: &bool, _, cx| {
                    this.task_filter.show_done = *checked;
                    cx.notify();
                }),
            ))
            .child(div().flex_1())
            .child(
                button(
                    "Diese Aufgaben kopieren",
                    !groups.is_empty(),
                    t,
                    self.act(cx, move |this, _, _| {
                        this.copy_tasks(tasks_as_text(&listed))
                    }),
                )
                .tooltip(hint(
                    "Kopiert, was hier aufgelistet ist, ohne die Titel der Meetings.",
                )),
            )
            .into_any_element()
    }

    pub(super) fn tasks_page(
        &mut self,
        t: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let adding = self.add_task_row(t, window, cx);
        let groups: Vec<TaskGroup> =
            group_by_meeting(visible_tasks(&self.tasks, &self.task_filter));
        let filters = self.task_filters(&groups, t, window, cx);
        let empty = groups.is_empty().then(|| {
            text(
                if self.tasks.is_empty() {
                    "Hier erscheinen die Aufgaben aus deinen Meeting-Zusammenfassungen und alle, die du selbst anlegst. Fasse ein Meeting zusammen, um welche zu bekommen."
                } else {
                    "Keine Aufgabe zu sehen. Vielleicht blendet deine Auswahl oben welche aus."
                },
                t.text,
            )
        });
        let mut list = Vec::new();
        for (position, group) in groups.iter().enumerate() {
            let heading = match &group.meeting {
                Some((id, title)) => {
                    let id = *id;
                    link(
                        if title.trim().is_empty() {
                            "Meeting ohne Titel"
                        } else {
                            title
                        },
                        t,
                        self.act(cx, move |this, _, _| this.show_meeting_of_task(id)),
                    )
                    .tooltip(hint("Dieses Meeting anzeigen"))
                    .into_any_element()
                }
                None => strong("Von Hand hinzugefügt", t).into_any_element(),
            };
            list.push(
                div()
                    .when(position > 0, |heading| heading.pt(px(GROUP_GAP - LINE_GAP)))
                    .child(heading)
                    .into_any_element(),
            );
            for task in &group.tasks {
                let editing = self
                    .editing_task
                    .as_ref()
                    .is_some_and(|(id, _)| *id == task.id);
                list.push(if editing {
                    self.edit_task_row(t, window, cx)
                } else {
                    self.task_row(task, t, cx)
                });
            }
        }
        column()
            .size_full()
            .child(adding)
            .child(div().pt(px(LINE_GAP)).child(filters))
            .child(separator(t))
            .children(empty)
            .child(scroll_area("tasks", list))
            .into_any_element()
    }

    fn task_row(&self, task: &Task, t: &Tokens, cx: &mut Context<Self>) -> AnyElement {
        let (id, done) = (task.id, task.done);
        let words = |words: &str, color| {
            let line = text(words.to_string(), color);
            if done { line.line_through() } else { line }
        };
        let draft = TaskDraft {
            who: task.who.clone(),
            what: task.what.clone(),
            due: task.due.clone(),
        };
        let what = task.what.clone();
        wrapping_row()
            .child(checkbox(
                "",
                done,
                t,
                cx.listener(move |this, checked: &bool, _, cx| {
                    let saved = this.shared.store().set_task_done(id, *checked);
                    this.task_changed(saved);
                    cx.notify();
                }),
            ))
            .when(!task.who.is_empty(), |row| {
                row.child(words(&task.who, t.strong))
            })
            .child(words(&task.what, t.reading))
            .when(!task.due.is_empty(), |row| {
                row.child(words(&task.due, t.quiet))
            })
            .child(small_button(
                "Bearbeiten",
                t,
                self.act(cx, move |this, _, _| {
                    this.editing_task = Some((
                        id,
                        TaskDraft {
                            who: draft.who.clone(),
                            what: draft.what.clone(),
                            due: draft.due.clone(),
                        },
                    ));
                }),
            ))
            .child(small_button(
                "Löschen",
                t,
                self.act(cx, move |this, _, _| {
                    this.confirm = Some(Confirm::DeleteTask(id, what.clone()));
                }),
            ))
            .into_any_element()
    }
}
