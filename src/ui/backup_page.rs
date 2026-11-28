//! Backing up and restoring: in Settings, and in a window of its own when the data can't be opened
//! at the start, as that's when a backup is needed most.

use super::fields::{FieldId, FieldLook, Fields, field};
use super::look::{self, Tokens, button, column, row, spinner, text};
use super::{MainWindow, scroll_area};
use crate::app::Shared;
use crate::backup::{self, BackupInfo, EXTENSION, MIN_PASSPHRASE_CHARS};
use gpui::{
    AnyElement, AppContext, ClickEvent, Context, Entity, IntoElement, ParentElement, Render,
    Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_component::input::InputState;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};

const WHAT_IS_IN_IT: &str = "Eine Sicherung enthält Verlauf, Wörterbuch, Meetings mit Transkripten und Zusammenfassungen, Aufgaben, Sprecher und ihre Stimmabdrücke, Einstellungen und das behaltene Meeting-Audio, in einer Datei, verschlüsselt mit einer Passphrase, die du wählst. Damit bekommst du deine Daten auf einem anderen Rechner oder nach dem Zurücksetzen deines Windows-Passworts zurück. Die Modelle sind nicht enthalten, Lokalschrift lädt sie dann neu herunter.";
const KEEP_IT_ELSEWHERE: &str = "Speichere die Sicherung nicht nur auf diesem Rechner, sondern etwa auf einem USB-Stick oder in deinem Cloud-Speicher. Ohne die Passphrase lässt sie sich nicht öffnen, von niemandem. Vergisst du sie, ist die Sicherung verloren. Eine Sicherung zeigt nur den Stand von dem Moment, in dem du sie erstellst.";
const WHAT_RESTORING_DOES: &str = "Ersetzt alle Daten von Lokalschrift auf diesem Rechner durch die einer Sicherung. Was jetzt hier ist, legt Lokalschrift in einen Ordner im Datenordner, gelöscht wird nichts.";

#[derive(Clone, Copy, PartialEq)]
enum Work {
    Backing,
    Restoring,
}

struct Job {
    work: Work,
    result: Receiver<Result<BackupInfo, String>>,
}

/// What the backup and restore forms hold while the window is open.
#[derive(Default)]
pub(super) struct BackupForm {
    pub passphrase: String,
    pub repeat: String,
    restore_from: Option<PathBuf>,
    pub restore_passphrase: String,
    job: Option<Job>,
    backup_note: Option<(String, bool)>,
    restore_note: Option<String>,
    restore_ready: Option<BackupInfo>,
}

/// Something to call once a job is done, so the window draws its result.
type Wake = Arc<dyn Fn() + Send + Sync>;

fn run_job(
    work: Work,
    wake: Wake,
    job: impl FnOnce() -> anyhow::Result<BackupInfo> + Send + 'static,
) -> Job {
    let (sender, result) = mpsc::channel();
    let started = std::thread::Builder::new()
        .name("backup".into())
        .spawn(move || {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job))
                .unwrap_or_else(|_| {
                    Err(anyhow::anyhow!(
                        "Lokalschrift ist auf einen internen Fehler gestoßen."
                    ))
                })
                .map_err(|error| format!("{error:#}"));
            let _ = sender.send(outcome);
            wake();
        });
    if started.is_err() {
        let (sender, failed) = mpsc::channel();
        let _ = sender.send(Err("Das konnte nicht gestartet werden.".to_string()));
        return Job {
            work,
            result: failed,
        };
    }
    Job { work, result }
}

/// Drop a passphrase's text once it's been used, so it doesn't stay in the form.
fn forget(text: &mut String) {
    // Overwritten before it's freed, as far as a String allows.
    // SAFETY: zero bytes are valid UTF-8.
    unsafe { text.as_bytes_mut().fill(0) };
    text.clear();
}

/// A window with the backup forms.
pub(super) trait HasBackup: Fields + Render {
    fn form(&mut self) -> &mut BackupForm;
    /// What wakes the window from the thread a job runs on.
    fn waker(&self) -> Wake;
    /// The backup is unpacked, and the person asked to restart, which puts it in place.
    fn restart_to_restore(&mut self, cx: &mut Context<Self>);
}

/// A click handler that changes the form's window and draws it again.
fn act<V: HasBackup>(
    cx: &mut Context<V>,
    f: impl Fn(&mut V, &mut Context<V>) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static {
    cx.listener(move |view, _: &ClickEvent, _, cx| {
        f(view, cx);
        cx.notify();
    })
}

impl BackupForm {
    fn busy(&self) -> Option<Work> {
        self.job.as_ref().map(|job| job.work)
    }

    /// Pick up a finished job's result.
    fn poll(&mut self) {
        let Some(job) = &self.job else { return };
        let Ok(outcome) = job.result.try_recv() else {
            return;
        };
        let work = job.work;
        self.job = None;
        match (work, outcome) {
            (Work::Backing, Ok(info)) => {
                self.backup_note = Some((
                    format!(
                        "Die Sicherung ist erstellt und wurde zur Probe geöffnet. Sie enthält das Meeting-Audio von {} Meetings.",
                        info.meetings_with_audio
                    ),
                    true,
                ));
            }
            (Work::Backing, Err(error)) => {
                self.backup_note = Some((
                    format!("Die Sicherung konnte nicht erstellt werden: {error}"),
                    false,
                ));
            }
            (Work::Restoring, Ok(info)) => {
                self.restore_note = None;
                self.restore_ready = Some(info);
            }
            (Work::Restoring, Err(error)) => {
                self.restore_note = Some(error);
            }
        }
    }
}

/// Making a backup, in Settings.
pub(super) fn backup_ui(
    view: &mut MainWindow,
    t: &Tokens,
    window: &mut Window,
    cx: &mut Context<MainWindow>,
) -> AnyElement {
    view.backup.poll();
    let first = field(
        view,
        FieldId::Passphrase,
        FieldLook::new("Passphrase").width(320.0).masked(),
        t,
        window,
        cx,
    );
    let second = field(
        view,
        FieldId::Repeat,
        FieldLook::new("Passphrase wiederholen")
            .width(320.0)
            .masked(),
        t,
        window,
        cx,
    );
    let form = &view.backup;
    let long_enough = form.passphrase.chars().count() >= MIN_PASSPHRASE_CHARS;
    let same = form.passphrase == form.repeat;
    let check = if !form.passphrase.is_empty() && !long_enough {
        Some(format!("Mindestens {MIN_PASSPHRASE_CHARS} Zeichen."))
    } else if !form.repeat.is_empty() && !same {
        Some("Die Wiederholung stimmt nicht überein.".to_string())
    } else {
        None
    };
    let ready = long_enough && same && form.busy().is_none();
    let backing = form.busy() == Some(Work::Backing);
    let note = form.backup_note.as_ref().map(|(text, _)| text.clone());
    let shared = Arc::clone(&view.shared);
    column()
        .child(text(WHAT_IS_IN_IT, t.text))
        .child(text(KEEP_IT_ELSEWHERE, t.quiet))
        .child(div().pt(px(4.0)).child(first))
        .child(second)
        .children(check.map(|check| text(check, t.text)))
        .child(row().child(button(
            "Sicherung erstellen…",
            ready,
            t,
            act(cx, move |view: &mut MainWindow, _| {
                let Some(target) = rfd::FileDialog::new()
                    .set_title("Sicherung speichern")
                    .set_file_name(format!(
                        "Lokalschrift-Sicherung-{}.{EXTENSION}",
                        chrono::Local::now().format("%Y-%m-%d")
                    ))
                    .add_filter("Sicherung von Lokalschrift", &[EXTENSION])
                    .save_file()
                else {
                    return;
                };
                let passphrase = std::mem::take(&mut view.backup.passphrase);
                forget(&mut view.backup.repeat);
                let shared = Arc::clone(&shared);
                view.backup.backup_note = None;
                let wake = view.waker();
                view.backup.job = Some(run_job(Work::Backing, wake, move || {
                    let mut passphrase = passphrase;
                    let export =
                        |path: &Path, key: &[u8; 32]| shared.store().export_encrypted(path, key);
                    let result = backup::create(&target, &passphrase, &shared.data_dir, &export);
                    forget(&mut passphrase);
                    result
                }));
            }),
        )))
        .when(backing, |column| {
            column.child(
                row()
                    .child(spinner(t))
                    .child(text("Wird gesichert und zur Probe geöffnet…", t.text)),
            )
        })
        .children(note.map(|note| text(note, t.text)))
        .into_any_element()
}

/// Restoring a backup. `blocked` says why it can't be done right now.
pub(super) fn restore_ui<V: HasBackup>(
    view: &mut V,
    data_dir: &Path,
    blocked: Option<&'static str>,
    t: &Tokens,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    view.form().poll();
    // Also one unpacked earlier, such as before the window was closed: the next start would put it in
    // place, so it has to show, and be possible to call off.
    let form = view.form();
    if form.restore_ready.is_some() || (form.busy().is_none() && backup::restore_waiting(data_dir))
    {
        let made = match &form.restore_ready {
            Some(info) if !info.created.is_empty() => {
                format!("Die Sicherung vom {}", info.created)
            }
            _ => "Eine Sicherung".to_string(),
        };
        let note = form.restore_note.clone();
        let cancel_dir = data_dir.to_path_buf();
        return column()
            .child(text(
                format!("{made} ist geprüft und bereit. Beim nächsten Start setzt Lokalschrift sie ein, auch wenn es mit Windows startet. Was dann hier ist, liegt danach in einem Ordner „vor-wiederherstellung-…“ im Datenordner, auch was du bis dahin noch diktierst oder aufnimmst."),
                t.text,
            ))
            .child(
                row()
                    .child(button(
                        "Jetzt neu starten",
                        true,
                        t,
                        act(cx, |view: &mut V, cx| view.restart_to_restore(cx)),
                    ))
                    .child(button(
                        "Nicht wiederherstellen",
                        true,
                        t,
                        act(cx, move |view: &mut V, _| {
                            let form = view.form();
                            match backup::cancel_restore(&cancel_dir) {
                                Ok(()) => {
                                    form.restore_ready = None;
                                    form.restore_note =
                                        Some("Die Sicherung wird nicht eingesetzt.".to_string());
                                }
                                Err(error) => {
                                    form.restore_note = Some(format!(
                                        "Das ließ sich nicht abbrechen: {error}. Lösche den Ordner {} selbst.",
                                        backup::staging_dir(&cancel_dir).display()
                                    ));
                                }
                            }
                        }),
                    )),
            )
            .children(note.map(|note| text(note, t.text)))
            .into_any_element();
    }
    let passphrase = field(
        view,
        FieldId::RestorePassphrase,
        FieldLook::new("Passphrase der Sicherung")
            .width(320.0)
            .masked(),
        t,
        window,
        cx,
    );
    let form = view.form();
    let idle = form.busy().is_none();
    let chosen = form.restore_from.as_ref().map(|source| {
        source
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    });
    let ready = form.restore_from.is_some()
        && !form.restore_passphrase.is_empty()
        && blocked.is_none()
        && idle;
    let restoring = form.busy() == Some(Work::Restoring);
    let note = form.restore_note.clone();
    let target_dir = data_dir.to_path_buf();
    column()
        .child(text(WHAT_RESTORING_DOES, t.text))
        .child(
            row()
                .pt(px(4.0))
                .child(button(
                    "Sicherung auswählen…",
                    idle,
                    t,
                    act(cx, |view: &mut V, _| {
                        if let Some(source) = rfd::FileDialog::new()
                            .set_title("Sicherung auswählen")
                            .add_filter("Sicherung von Lokalschrift", &[EXTENSION])
                            .add_filter("Alle Dateien", &["*"])
                            .pick_file()
                        {
                            let form = view.form();
                            form.restore_from = Some(source);
                            form.restore_note = None;
                        }
                    }),
                ))
                .children(chosen.map(|name| text(name, t.text))),
        )
        .child(passphrase)
        .children(blocked.map(|reason| text(reason, t.text)))
        .child(row().child(button(
            "Wiederherstellen",
            ready,
            t,
            act(cx, move |view: &mut V, _| {
                let wake = view.waker();
                let form = view.form();
                let Some(source) = form.restore_from.clone() else {
                    return;
                };
                let passphrase = std::mem::take(&mut form.restore_passphrase);
                let data_dir = target_dir.clone();
                form.restore_note = None;
                form.job = Some(run_job(Work::Restoring, wake, move || {
                    let mut passphrase = passphrase;
                    let result = backup::prepare_restore(&source, &passphrase, &data_dir);
                    forget(&mut passphrase);
                    result
                }));
            }),
        )))
        .when(restoring, |column| {
            column.child(
                row()
                    .child(spinner(t))
                    .child(text("Die Sicherung wird geprüft und entpackt…", t.text)),
            )
        })
        .children(note.map(|note| text(note, t.text)))
        .into_any_element()
}

impl HasBackup for MainWindow {
    fn form(&mut self) -> &mut BackupForm {
        &mut self.backup
    }

    fn waker(&self) -> Wake {
        let shared: Arc<Shared> = Arc::clone(&self.shared);
        Arc::new(move || shared.request_repaint())
    }

    fn restart_to_restore(&mut self, _: &mut Context<Self>) {
        self.send(crate::app::Event::RestartToRestore);
    }
}

/// The window shown at the start when the data can't be opened, offering to restore a backup.
struct RestoreWindow {
    data_dir: PathBuf,
    problem: String,
    form: BackupForm,
    restart: Arc<AtomicBool>,
    inputs: HashMap<FieldId, Entity<InputState>>,
    wake: Wake,
    dark: Option<bool>,
}

impl Fields for RestoreWindow {
    fn inputs(&mut self) -> &mut HashMap<FieldId, Entity<InputState>> {
        &mut self.inputs
    }

    fn text_mut(&mut self, id: FieldId) -> Option<&mut String> {
        (id == FieldId::RestorePassphrase).then_some(&mut self.form.restore_passphrase)
    }
}

impl HasBackup for RestoreWindow {
    fn form(&mut self) -> &mut BackupForm {
        &mut self.form
    }

    fn waker(&self) -> Wake {
        Arc::clone(&self.wake)
    }

    fn restart_to_restore(&mut self, cx: &mut Context<Self>) {
        self.restart.store(true, Ordering::SeqCst);
        cx.quit();
    }
}

impl Render for RestoreWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        look::begin_frame();
        let t = Tokens::of(window.appearance());
        if self.dark != Some(t.dark) {
            self.dark = Some(t.dark);
            look::apply_component_theme(&t, cx);
        }
        let data_dir = self.data_dir.clone();
        let form = restore_ui(self, &data_dir, None, &t, window, cx);
        let contents = vec![
            look::heading("Lokalschrift kann deine Daten nicht öffnen", &t).into_any_element(),
            text(self.problem.clone(), t.text).into_any_element(),
            text(
                "Hast du eine Sicherung, kannst du sie hier wiederherstellen. Sonst schließe dieses Fenster, deine Daten bleiben dann, wie sie sind.",
                t.text,
            )
            .into_any_element(),
            div().pt(px(look::ITEM_GAP)).child(form).into_any_element(),
        ];
        div()
            .size_full()
            .flex()
            .flex_col()
            .p(px(look::PAGE_MARGIN))
            .bg(t.panel)
            .font_family(look::FONT)
            .text_size(px(look::TEXT_SIZE))
            .text_color(t.text)
            .child(scroll_area("restore", contents))
    }
}

/// Offer to restore a backup because the data can't be opened, explaining `problem`. Returns true if
/// one is unpacked and Lokalschrift should restart to put it in place.
pub fn run_restore(data_dir: PathBuf, problem: String) -> anyhow::Result<bool> {
    use futures::StreamExt;
    let restart = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&restart);
    let opened = Arc::new(AtomicBool::new(false));
    let opened_flag = Arc::clone(&opened);
    // gpui panics when it can't set up DirectX, which is reported like a window that didn't open.
    let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        gpui_platform::application()
            .with_assets(look::Icons)
            .run(move |cx: &mut gpui::App| {
                gpui_component::init(cx);
                look::load_font(cx);
                let (wake, mut woken) = futures::channel::mpsc::unbounded::<()>();
                let wake: Wake = Arc::new(move || {
                    let _ = wake.unbounded_send(());
                });
                let bounds = gpui::Bounds::centered(None, gpui::size(px(620.0), px(460.0)), cx);
                let options = gpui::WindowOptions {
                    window_bounds: Some(gpui::WindowBounds::Windowed(bounds)),
                    titlebar: Some(gpui::TitlebarOptions {
                        title: Some("Lokalschrift".into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                };
                let mut view = None;
                let opened_window = cx.open_window(options, |window, cx| {
                    let restore = cx.new(|_| RestoreWindow {
                        data_dir: data_dir.clone(),
                        problem: problem.clone(),
                        form: BackupForm::default(),
                        restart: Arc::clone(&flag),
                        inputs: HashMap::new(),
                        wake,
                        dark: None,
                    });
                    view = Some(restore.downgrade());
                    cx.new(|cx| gpui_component::Root::new(restore, window, cx))
                });
                match (opened_window, view) {
                    (Ok(_), Some(view)) => {
                        opened_flag.store(true, Ordering::SeqCst);
                        cx.spawn(async move |cx| {
                            while woken.next().await.is_some() {
                                if view.update(cx, |_, cx| cx.notify()).is_err() {
                                    break;
                                }
                            }
                        })
                        .detach();
                    }
                    (result, _) => {
                        if let Err(error) = result {
                            crate::log::error(&format!(
                                "the restore window couldn't open: {error:#}"
                            ));
                        }
                        cx.quit();
                    }
                }
            });
    }));
    if ran.is_err() || !opened.load(Ordering::SeqCst) {
        anyhow::bail!("the restore window couldn't open");
    }
    Ok(restart.load(Ordering::SeqCst))
}
