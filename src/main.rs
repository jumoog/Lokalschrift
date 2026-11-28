#![windows_subsystem = "windows"]

use lokalschrift::app::open_window;
use lokalschrift::autostart::IN_TRAY;
use lokalschrift::backup::{self, RESTARTED};
use lokalschrift::instance::{OPEN_REQUESTS, OpenRequests, ask_running_to_open};
use lokalschrift::secure::{KeyUnavailable, load_keys};
use lokalschrift::shell;
use lokalschrift::wide;
use std::sync::Arc;
use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};

fn fail(title: &str, text: &str) -> ! {
    // SAFETY: both strings are valid and NUL-terminated.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide(text).as_ptr(),
            wide(title).as_ptr(),
            MB_OK | MB_ICONERROR,
        )
    };
    std::process::exit(1);
}

fn main() {
    // Sharp at every scaling from the start, before the tray draws its icon at the size Windows shows it.
    // The window would set this later anyway, the same way.
    // SAFETY: no pointers are involved, and a failure leaves things as they were.
    unsafe {
        windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        )
    };
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.first().is_some_and(|a| a == "--self-test") {
        std::process::exit(lokalschrift::selftest::run(&arguments[1..]));
    }
    // Starting with Windows stays in the tray. Anyone starting Lokalschrift by hand wants to see it.
    let in_tray = arguments.iter().any(|a| a == IN_TRAY);

    let data_dir = match lokalschrift::data_dir() {
        Ok(dir) => dir,
        Err(error) => fail("Lokalschrift konnte nicht starten", &error.to_string()),
    };
    if let Err(error) = std::fs::create_dir_all(&data_dir) {
        fail("Lokalschrift konnte nicht starten", &error.to_string());
    }
    lokalschrift::log::init(&data_dir);

    // Restarted to put a backup in place: the instance that asked is still ending.
    if arguments.iter().any(|a| a == RESTARTED) {
        wait_for_running_instance_to_end();
    }
    // SAFETY: the name is valid, and this handle is meant to stay open for the program's life.
    let _instance = unsafe {
        CreateMutexW(
            std::ptr::null(),
            0,
            wide("Local\\lokalschrift-single-instance").as_ptr(),
        )
    };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        lokalschrift::log::info("Lokalschrift läuft bereits");
        if !in_tray && !ask_running_to_open(OPEN_REQUESTS) {
            fail(
                "Lokalschrift läuft bereits",
                "Es läuft eine Kopie von Lokalschrift, die sich nicht zum Öffnen auffordern lässt, vermutlich eine ältere. Um diese hier zu nutzen, beende zuerst die andere: Klicke mit rechts auf ihr Symbol neben der Uhr, das auch unter dem Pfeil dort liegen kann, und wähle „Beenden“ (ältere Versionen: „Quit“).",
            );
        }
        return;
    }
    let open_requests = OpenRequests::create(OPEN_REQUESTS);

    // Before anything opens the data, and only once no other instance can be using it.
    let replaced = match backup::apply_restore(&data_dir) {
        Ok(replaced) => replaced,
        Err(error) => fail(
            "Die Sicherung konnte nicht eingesetzt werden",
            &format!(
                "{error:#}\n\nLokalschrift versucht es beim nächsten Start erneut, oft hilft es, kurz zu warten. Willst du die Sicherung doch nicht einsetzen, lösche den Ordner {} und verschiebe, was schon in einem Ordner „vor-wiederherstellung-…“ liegt, zurück nach {}.",
                backup::staging_dir(&data_dir).display(),
                data_dir.display()
            ),
        ),
    };

    let runtime_dir = match lokalschrift::runtime::runtime_dir() {
        Ok(dir) => dir,
        Err(error) => fail("Lokalschrift konnte nicht starten", &error.to_string()),
    };
    if let Err(error) = lokalschrift::runtime::prepare(&runtime_dir) {
        fail("Lokalschrift konnte nicht starten", &error.to_string());
    }
    lokalschrift::autostart::repair();
    let keys = match load_keys(&data_dir) {
        Ok(keys) => keys,
        Err(error) => {
            if error.downcast_ref::<KeyUnavailable>().is_some() {
                offer_restore(&data_dir, &error.to_string());
            }
            fail("Lokalschrift konnte nicht starten", &error.to_string());
        }
    };
    let forced_device = std::env::var("LOKALSCHRIFT_DEVICE")
        .ok()
        .filter(|d| d != "auto");
    let shared = match lokalschrift::app::start(data_dir.clone(), runtime_dir, keys, forced_device)
    {
        Ok(shared) => shared,
        Err(error) => {
            if let Some(unavailable) = error.downcast_ref::<KeyUnavailable>() {
                offer_restore(&data_dir, &unavailable.to_string());
            }
            lokalschrift::log::error(&format!("Lokalschrift couldn't start: {error}"));
            fail(
                "Lokalschrift konnte nicht starten",
                &format!(
                    "Einzelheiten stehen in {}.",
                    data_dir.join("lokalschrift.log").display()
                ),
            );
        }
    };

    if let Some(aside) = replaced {
        shell::send(shell::Command::Notify(format!(
            "Die Sicherung ist wiederhergestellt. Was vorher hier war, liegt in {}. Brauchst du es nicht mehr, lösche den Ordner.",
            aside.display()
        )));
    }

    if let Some(requests) = open_requests {
        let shared = Arc::clone(&shared);
        requests.forward(move || open_window(&shared));
    }
    if !in_tray {
        open_window(&shared);
    }

    // Runs until the program exits. If the window can't open, dictation and the tray keep working.
    lokalschrift::ui::run(shared);
}

/// The data can't be opened, so offer to restore a backup instead of only saying so. Ends the program:
/// restarted if a backup was unpacked, as that start puts it in place.
fn offer_restore(data_dir: &std::path::Path, problem: &str) -> ! {
    lokalschrift::log::warn("the data can't be opened, so restoring a backup is offered");
    match lokalschrift::ui::run_restore(data_dir.to_path_buf(), problem.to_string()) {
        Ok(true) => match backup::restart() {
            Ok(()) => std::process::exit(0),
            Err(error) => fail(
                "Lokalschrift konnte nicht neu starten",
                &format!(
                    "Die Sicherung ist bereit und wird beim nächsten Start eingesetzt. Starte Lokalschrift selbst. ({error:#})"
                ),
            ),
        },
        Ok(false) => std::process::exit(1),
        Err(error) => {
            lokalschrift::log::error(&format!("the restore window couldn't open: {error}"));
            fail("Lokalschrift kann deine Daten nicht öffnen", problem);
        }
    }
}

/// Wait, up to half a minute, until the instance of Lokalschrift that's running has ended.
fn wait_for_running_instance_to_end() {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::Storage::FileSystem::SYNCHRONIZE;
    use windows_sys::Win32::System::Threading::OpenMutexW;
    let name = wide(r"Local\lokalschrift-single-instance");
    for _ in 0..300 {
        // SAFETY: the name is NUL-terminated, and a handle that comes back is closed right away.
        let running = unsafe {
            let handle = OpenMutexW(SYNCHRONIZE, 0, name.as_ptr());
            if handle.is_null() {
                false
            } else {
                CloseHandle(handle);
                true
            }
        };
        if !running {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}
