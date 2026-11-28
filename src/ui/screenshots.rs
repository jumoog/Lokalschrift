//! Pictures of every page, light and dark, for looking at them. The pages are drawn by real windows
//! placed off the screen, as gpui's test windows draw nothing, and copied out of them with
//! PrintWindow, which also captures what DirectX drew.

use super::look::{self, Icons};
use super::settings_page::SettingsSection;
use super::{Confirm, MainWindow, MeetingView, Tab, hwnd_of};
use crate::app::Shared;
use gpui::{AppContext, Entity, px};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// Asks PrintWindow for what DirectX drew, not only what GDI did.
const PW_RENDERFULLCONTENT: u32 = 2;
const PW_CLIENTONLY: u32 = 1;

/// The window's inside, as an image.
fn capture(window: isize) -> image::RgbaImage {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
        DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    };
    use windows_sys::Win32::Storage::Xps::PrintWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect;
    // SAFETY: every handle is created here, checked, and released before returning; the bitmap's
    // bits are read only while it exists and within its size.
    unsafe {
        let mut rect: RECT = std::mem::zeroed();
        GetClientRect(window as _, &mut rect);
        let (width, height) = (rect.right - rect.left, rect.bottom - rect.top);
        let screen = GetDC(std::ptr::null_mut());
        let dc = CreateCompatibleDC(screen);
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(
            dc,
            &info,
            DIB_RGB_COLORS,
            &mut bits,
            std::ptr::null_mut(),
            0,
        );
        assert!(
            !bitmap.is_null() && !bits.is_null(),
            "no bitmap to draw into"
        );
        let old = SelectObject(dc, bitmap);
        let printed = PrintWindow(window as _, dc, PW_CLIENTONLY | PW_RENDERFULLCONTENT);
        assert!(printed != 0, "PrintWindow failed");
        let count = (width * height) as usize;
        let pixels = std::slice::from_raw_parts(bits as *const u8, count * 4);
        let rgba = pixels
            .chunks(4)
            .flat_map(|pixel| [pixel[2], pixel[1], pixel[0], 255])
            .collect();
        SelectObject(dc, old);
        DeleteObject(bitmap);
        DeleteDC(dc);
        ReleaseDC(std::ptr::null_mut(), screen);
        image::RgbaImage::from_raw(width as u32, height as u32, rgba).unwrap()
    }
}

/// What to do to the window before drawing one page.
type Step = Box<dyn Fn(&mut MainWindow, &Arc<Shared>, i64)>;

fn steps() -> Vec<(&'static str, Step)> {
    fn tab(tab: Tab) -> Step {
        Box::new(move |main, _, _| main.tab = tab)
    }
    fn section(section: SettingsSection) -> Step {
        Box::new(move |main, _, _| {
            main.tab = Tab::Settings;
            main.settings_section = section;
        })
    }
    vec![
        ("verlauf", tab(Tab::History)),
        ("aufgaben", tab(Tab::Tasks)),
        ("woerterbuch", tab(Tab::Dictionary)),
        ("einstellungen-diktat", section(SettingsSection::Dictation)),
        ("einstellungen-meetings", section(SettingsSection::Meetings)),
        ("einstellungen-sprecher", section(SettingsSection::Speakers)),
        (
            "einstellungen-zusammenfassungen",
            section(SettingsSection::Summaries),
        ),
        ("einstellungen-modelle", section(SettingsSection::Models)),
        ("einstellungen-allgemein", section(SettingsSection::General)),
        ("einstellungen-sicherung", section(SettingsSection::Backup)),
        ("einstellungen-ueber", section(SettingsSection::About)),
        (
            "einstellungen-diktat-whisper",
            Box::new(|main, _, _| {
                main.settings_section = SettingsSection::Dictation;
                main.speech_model = "whisper";
            }),
        ),
        (
            "rueckfrage-stimmen",
            Box::new(|main, _, _| {
                main.speech_model = "parakeet";
                main.settings_section = SettingsSection::Meetings;
                main.confirm = Some(Confirm::RecognizeVoices);
            }),
        ),
        (
            "transkript",
            Box::new(|main, _, id| {
                main.confirm = None;
                main.tab = Tab::Meetings;
                main.choose_meeting(id);
            }),
        ),
        (
            "kein-vorschlag",
            Box::new(|main, _, _| {
                main.recognize = true;
                main.stale = true;
            }),
        ),
        (
            "vorschlag",
            Box::new(|main, shared, id| {
                shared
                    .store()
                    .set_meeting_voices(
                        id,
                        "eres2net",
                        &[
                            crate::meetings::VoicePrint {
                                speaker: "3".to_string(),
                                seconds: 60.0,
                                print: vec![1.0, 0.0],
                            },
                            crate::meetings::VoicePrint {
                                speaker: "2".to_string(),
                                seconds: 0.0,
                                print: Vec::new(),
                            },
                        ],
                    )
                    .unwrap();
                main.stale = true;
            }),
        ),
        (
            "benannt",
            Box::new(|main, _, id| main.name_speaker(id, "1", "Anna")),
        ),
        (
            "benannt-einwuerfe",
            Box::new(|main, _, id| main.name_speaker(id, "2", "Ben")),
        ),
        (
            "einstellungen-sprecher-fehlt",
            section(SettingsSection::Speakers),
        ),
        (
            "wort-korrigieren",
            Box::new(|main, _, _| {
                main.tab = Tab::Meetings;
                main.correcting = Some(super::Correction {
                    part: 1,
                    word: "Zahlen".to_string(),
                    replacement: String::new(),
                    add_to_dictionary: true,
                });
            }),
        ),
        (
            "zusammenfassung",
            Box::new(|main, _, _| {
                main.correcting = None;
                main.view = MeetingView::Summary;
            }),
        ),
    ]
}

/// Open the window off the screen, at the size it opens at, in one theme.
fn open_off_screen(
    shared: Arc<Shared>,
    dark: bool,
    cx: &mut gpui::App,
) -> (Entity<MainWindow>, isize) {
    let options = gpui::WindowOptions {
        window_bounds: Some(gpui::WindowBounds::Windowed(gpui::Bounds::centered(
            None,
            gpui::size(px(super::WINDOW_WIDTH), px(super::WINDOW_HEIGHT)),
            cx,
        ))),
        titlebar: Some(gpui::TitlebarOptions {
            title: Some("Lokalschrift".into()),
            ..Default::default()
        }),
        focus: false,
        show: false,
        ..Default::default()
    };
    let mut view = None;
    let mut hwnd = 0;
    cx.open_window(options, |window, cx| {
        hwnd = hwnd_of(window).expect("a window handle");
        let main = cx.new(|_| {
            let mut main = MainWindow::new(shared);
            main.theme = Some(dark);
            main
        });
        view = Some(main.clone());
        cx.new(|cx| gpui_component::Root::new(main, window, cx))
    })
    .expect("a window");
    (view.unwrap(), hwnd)
}

/// Give the window the size it opens at, move it off the screen and show it there. Called outside gpui's
/// updates, as gpui only hears of the new size while it isn't busy.
fn move_off_screen(hwnd: isize) {
    super::place(hwnd, super::WINDOW_WIDTH, super::WINDOW_HEIGHT);
    // Moved off the screen by Windows rather than opened there, which keeps that size.
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos, ShowWindow,
    };
    // SAFETY: `hwnd` is the window just opened.
    unsafe {
        SetWindowPos(
            hwnd as _,
            std::ptr::null_mut(),
            -20000,
            -20000,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        // Shown only once it's off the screen, as nothing on the screen should flash.
        ShowWindow(hwnd as _, SW_SHOWNOACTIVATE);
    }
}

fn save(image: image::RgbaImage, folder: &Path, name: &str) {
    image.save(folder.join(format!("{name}.png"))).unwrap();
}

pub(super) fn draw_the_pages(made_up: fn() -> (Arc<Shared>, i64)) {
    // As the app does from its start, so the pictures are drawn at the scale the screen has.
    // SAFETY: no pointers are involved, and a failure leaves things as they were.
    unsafe {
        windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        )
    };
    let folder = PathBuf::from(
        std::env::var("LOKALSCHRIFT_RENDER_DIR").expect("LOKALSCHRIFT_RENDER_DIR names a folder"),
    );
    std::fs::create_dir_all(&folder).unwrap();
    // The question whether to record a meeting floats above other apps, drawn by the shell rather than
    // the window, and looks the same in either theme.
    let (width, height, pixels) = crate::shell::offer_pixels();
    let rgba = pixels
        .chunks(4)
        .flat_map(|pixel| [pixel[2], pixel[1], pixel[0], pixel[3]])
        .collect();
    image::RgbaImage::from_raw(width, height, rgba)
        .unwrap()
        .save(folder.join("einblendung-meeting.png"))
        .unwrap();

    gpui_platform::application()
        .with_assets(Icons)
        .with_quit_mode(gpui::QuitMode::Explicit)
        .run(move |cx: &mut gpui::App| {
            gpui_component::init(cx);
            look::load_font(cx);
            cx.spawn(async move |cx| {
                for (dark, theme) in [(true, "dark"), (false, "light")] {
                    let (shared, id) = made_up();
                    let (view, hwnd) =
                        cx.update(|cx| open_off_screen(Arc::clone(&shared), dark, cx));
                    move_off_screen(hwnd);
                    for (page, step) in steps() {
                        view.update(cx, |main, cx| {
                            step(main, &shared, id);
                            cx.notify();
                        });
                        // Time for a frame or two, and for the store's reload.
                        cx.background_executor()
                            .timer(Duration::from_millis(400))
                            .await;
                        save(capture(hwnd), &folder, &format!("{page}-{theme}"));
                    }
                    cx.update(|cx| {
                        for window in cx.windows() {
                            let _ = window.update(cx, |_, window, _| window.remove_window());
                        }
                    });
                }
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
}
