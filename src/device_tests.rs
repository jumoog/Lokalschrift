//! Tests that need real data or devices, run by hand with `lokalschrift-tests.exe --ignored`.

use crate::capture::{MeetingRecorder, Recorder};
use crate::insert::{self, AfterPaste};
use crate::meetings::{MIC_FILE, SYSTEM_FILE};
use crate::secure::{DATABASE_FILE, load_keys, read_audio};
use crate::store::Store;
use crate::test_support::temp_dir;
use std::path::PathBuf;
use std::sync::atomic::AtomicU32;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// What tests of the shell share: it can only start once per process, and one test at a time can
/// use it. Holds the loudness the overlay shows and what was chosen in the shell.
struct ShellForTests {
    level: Arc<AtomicU32>,
    chosen: Receiver<crate::shell::MenuChoice>,
}

fn shell_for_tests() -> std::sync::MutexGuard<'static, ShellForTests> {
    static SHELL: OnceLock<Mutex<ShellForTests>> = OnceLock::new();
    SHELL
        .get_or_init(|| {
            let level = Arc::new(AtomicU32::new(0));
            let (choices, chosen) = std::sync::mpsc::channel();
            crate::shell::start(Arc::clone(&level), "Lokalschrift test", choices);
            std::thread::sleep(Duration::from_millis(500));
            Mutex::new(ShellForTests { level, chosen })
        })
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// Data written by the Python version of Lokalschrift must stay readable.
#[test]
#[ignore = "needs LOKALSCHRIFT_COMPAT_DIR, made by the Python version"]
fn reads_data_from_the_python_version() {
    let dir = PathBuf::from(std::env::var("LOKALSCHRIFT_COMPAT_DIR").unwrap());
    let keys = load_keys(&dir).unwrap();
    let store = Store::open(&dir.join(DATABASE_FILE), &keys.database).unwrap();
    // The search leaves out what earlier runs of this test added below.
    assert_eq!(
        store.history("Python", 10).unwrap()[0].text,
        "Grüße aus Python"
    );
    assert_eq!(
        store.dictionary().unwrap(),
        [("fo wa".to_string(), "fova".to_string())]
    );
    assert_eq!(crate::settings::hotkey(&store).unwrap(), "F9");
    let meeting = &store.meetings("").unwrap()[0];
    assert_eq!(meeting.title, "Jour fixe über das Angebot");
    assert_eq!(meeting.num_speakers, Some(2));
    assert!(meeting.audio_sealed);
    let said = store.utterances(meeting.id).unwrap();
    assert_eq!(said[0].text, "Das Angebot liegt bei 78.800 Euro.");
    assert_eq!(said[0].speaker, "1");
    assert_eq!(store.speaker_names(meeting.id).unwrap()["1"], "Anna");
    assert_eq!(
        store.summary(meeting.id).unwrap().unwrap().0,
        "## Zusammenfassung\nKurz."
    );
    let audio = read_audio(
        &dir.join("meetings")
            .join(meeting.id.to_string())
            .join("system.enc"),
        &keys.audio,
        true,
    )
    .unwrap();
    assert_eq!(audio.len(), 40_000);
    assert_eq!(audio[1], 1000.0 / 32768.0);

    // And what Rust writes must be readable by Rust after reopening the same data.
    store
        .add_history("Grüße aus Rust", 1.0, 1.0, "NPU")
        .unwrap();
    assert_eq!(store.history("Rust", 10).unwrap()[0].text, "Grüße aus Rust");
}

/// Starts the real app, so needs LOKALSCHRIFT_TEST_DATA, a data folder with the models, and LOKALSCHRIFT_RUNTIME. It
/// talks on Pause and pastes nothing, as this dictation has no window to go to.
#[test]
#[ignore = "needs LOKALSCHRIFT_TEST_DATA and LOKALSCHRIFT_RUNTIME, and shows a tray notification"]
fn a_dictation_is_rewritten_by_the_real_model_and_keeps_the_original() {
    use crate::app::Event;
    use crate::settings::set_polishes_dictation;
    use std::sync::atomic::Ordering;
    use std::time::Instant;
    let data = PathBuf::from(std::env::var("LOKALSCHRIFT_TEST_DATA").unwrap());
    crate::log::init(&data);
    let keys = load_keys(&data).unwrap();
    {
        let store = Store::open(&data.join(DATABASE_FILE), &keys.database).unwrap();
        crate::settings::set_hotkey(&store, "Pause").unwrap();
        set_polishes_dictation(&store, true).unwrap();
    }
    let runtime = crate::runtime::runtime_dir().unwrap();
    crate::runtime::prepare(&runtime).unwrap();
    let shared = crate::app::start(data, runtime, keys, None).unwrap();
    let wait_for = |what: &str, ready: &dyn Fn() -> bool| {
        let started = Instant::now();
        while !ready() {
            assert!(started.elapsed().as_secs() < 240, "no {what}");
            std::thread::sleep(Duration::from_millis(250));
        }
        println!("{what} after {:.1}s", started.elapsed().as_secs_f64());
    };
    wait_for("language model", &|| {
        shared.polish_ready.load(Ordering::Relaxed)
    });

    let spoken = "Hallo Herr Brandt vielen Dank für Ihre Nachricht ich schaue mir das an und melde mich dann bei Ihnen";
    let before = shared.store().history("", 500).unwrap().len();
    shared
        .events
        .send(Event::Transcribed {
            text: spoken.to_string(),
            audio_seconds: 4.0,
            process_seconds: 0.2,
            device: "NPU".to_string(),
        })
        .unwrap();
    wait_for("rewritten dictation", &|| {
        shared.store().history("", 500).unwrap().len() > before
    });
    let entry = shared.store().history("", 10).unwrap().remove(0);
    println!("{} <- {:?}", entry.text, entry.original);
    assert_eq!(entry.original.as_deref(), Some(spoken));
    assert_ne!(entry.text, spoken);
}

/// Plays silence, so nothing can be heard, through the real output device.
#[test]
#[ignore = "opens the real audio output"]
fn a_part_of_a_meeting_plays_and_ends_by_itself() {
    use crate::secure::AudioWriter;
    let key = [6; 32];
    let dir = temp_dir();
    let mut writer = AudioWriter::create(&dir.join(MIC_FILE), &key).unwrap();
    writer.write_samples(&vec![0.0; 16_000]).unwrap();
    writer.close().unwrap();
    let player = crate::playback::Player::new();
    player.play(dir, key, "me", 0.0, 0.5);
    assert!(player.is_playing());
    std::thread::sleep(Duration::from_millis(1500));
    assert!(!player.is_playing());
    player.forget();
}

#[test]
#[ignore = "shows the question on screen and a real tray notification"]
fn the_question_stays_up_through_notifications_until_something_ends_it() {
    use crate::shell::{self, Color, Command, OfferEnd};
    let wait = Duration::from_millis(400);
    let test_shell = shell_for_tests();
    shell::send(Command::Icon(Color::Idle));

    shell::send(Command::OfferRecording);
    std::thread::sleep(wait);
    assert!(shell::offer_is_up());
    // Another notice doesn't replace it, as a notification would have.
    shell::send(Command::Notify("Lokalschrift test".to_string()));
    std::thread::sleep(wait);
    assert!(shell::offer_is_up());
    shell::send(Command::EndOffer(OfferEnd::Closed));
    std::thread::sleep(wait);
    assert!(!shell::offer_is_up());

    shell::send(Command::OfferRecording);
    shell::send(Command::EndOffer(OfferEnd::Withdrawn));
    std::thread::sleep(wait);
    assert!(!shell::offer_is_up());
    // Neither closing nor withdrawing it chose anything.
    assert_eq!(test_shell.chosen.try_recv().ok(), None);
}

#[test]
#[ignore = "changes the clipboard for a moment"]
fn quick_pastes_still_bring_back_the_clipboard() {
    let before = insert::snapshot().unwrap();
    insert::copy_private("was da war").unwrap();
    insert::lend_clipboard("erste Diktat", AfterPaste::Previous).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    insert::lend_clipboard("zweites Diktat", AfterPaste::Previous).unwrap();
    assert_eq!(insert::read_text().as_deref(), Some("zweites Diktat"));
    std::thread::sleep(Duration::from_millis(900));
    let after = insert::read_text();

    // Something copied during a paste is left alone.
    insert::lend_clipboard("drittes Diktat", AfterPaste::Previous).unwrap();
    insert::copy_private("neu kopiert").unwrap();
    std::thread::sleep(Duration::from_millis(900));
    let copied = insert::read_text();

    // Left there on request, with the marks that keep it out of clipboard history.
    insert::lend_clipboard("viertes Diktat", AfterPaste::Dictated).unwrap();
    std::thread::sleep(Duration::from_millis(900));
    let dictated = insert::read_text();
    let marked = insert::private_markers_present();

    // Emptied on request, once the app has had time to read it.
    insert::lend_clipboard("fünftes Diktat", AfterPaste::Nothing).unwrap();
    let during = insert::read_text();
    std::thread::sleep(Duration::from_millis(900));
    let emptied = insert::read_text();

    insert::restore(&before).unwrap();
    assert_eq!(after.as_deref(), Some("was da war"));
    assert_eq!(copied.as_deref(), Some("neu kopiert"));
    assert_eq!(dictated.as_deref(), Some("viertes Diktat"));
    assert!(marked);
    assert_eq!(during.as_deref(), Some("fünftes Diktat"));
    assert_eq!(emptied, None);
}

#[test]
#[ignore = "types into whichever window has focus"]
fn paste_into_focused_window() {
    insert::paste_text("Grüße von Lokalschrift, 78.800 Euro ", AfterPaste::Previous).unwrap();
    std::thread::sleep(Duration::from_millis(1200));
}

#[test]
#[ignore = "shows the overlay and badge on screen"]
fn indicators_show() {
    use crate::shell::{self, Color, Command};
    use std::sync::atomic::Ordering;
    let test_shell = shell_for_tests();
    let level = &test_shell.level;
    shell::send(Command::Icon(Color::Accent));
    shell::send(Command::ShowBars);
    for i in 0..30 {
        level.store((0.2 + (i % 7) as f32 * 0.12).to_bits(), Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(60));
    }
    shell::send(Command::ShowMessage {
        text: "Transcribing…".to_string(),
        color: Color::Busy,
        hide_after_ms: 0,
    });
    std::thread::sleep(Duration::from_millis(1500));
    shell::send(Command::HideOverlay);
    shell::send(Command::ShowBadge);
    std::thread::sleep(Duration::from_millis(1800));
    shell::send(Command::HideBadge);
    shell::send(Command::Remove);
    std::thread::sleep(Duration::from_millis(300));
}

#[test]
#[ignore = "changes the clipboard for a moment"]
fn clipboard_text_is_marked_private() {
    insert::copy_private("Lokalschrift test").unwrap();
    assert!(insert::private_markers_present());
}

#[test]
#[ignore = "opens the real microphone"]
fn dictation_capture_delivers_16_khz() {
    let mut recorder = Recorder::new();
    recorder.start().unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    let samples = recorder.stop();
    println!("captured {} samples", samples.len());
    assert!(
        (samples.len() as i64 - 24_000).abs() < 8_000,
        "{}",
        samples.len()
    );
}

#[test]
#[ignore = "records the real microphone and system audio"]
fn meeting_capture_writes_both_tracks() {
    let dir = temp_dir().join("1");
    let seconds: u64 = std::env::var("LOKALSCHRIFT_RECORD_SECONDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3);
    let recorder = MeetingRecorder::start(&dir, &[2; 32]).unwrap();
    println!("warnings: {:?}", recorder.warnings);
    std::thread::sleep(Duration::from_secs(seconds));
    assert!(recorder.stop().is_empty());
    for file in [MIC_FILE, SYSTEM_FILE] {
        let samples = read_audio(&dir.join(file), &[2; 32], false).unwrap();
        let energy: f64 = samples.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
        println!(
            "{file}: {:.1}s, rms {:.4}",
            samples.len() as f64 / 16_000.0,
            (energy / samples.len().max(1) as f64).sqrt()
        );
    }
    if let Ok(target) = std::env::var("LOKALSCHRIFT_KEEP_RECORDING") {
        let samples = read_audio(&dir.join(SYSTEM_FILE), &[2; 32], false).unwrap();
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        std::fs::write(target, bytes).unwrap();
    }
}

/// A file dialog's shell extensions can reset the DLL folder `prepare` sets. System32's own
/// onnxruntime.dll was then loaded for sherpa-onnx, which crashed importing a file.
#[test]
#[ignore = "needs LOKALSCHRIFT_RUNTIME, and changes the process's DLL folder"]
fn speaker_separation_uses_its_own_onnxruntime_after_the_dll_folder_is_reset() {
    use windows_sys::Win32::System::LibraryLoader::SetDllDirectoryW;
    let runtime = crate::runtime::runtime_dir().unwrap();
    crate::runtime::prepare(&runtime).unwrap();
    // SAFETY: a null path restores the default search order, as a shell extension might.
    assert_ne!(unsafe { SetDllDirectoryW(std::ptr::null()) }, 0);
    let _library = crate::diarize::load_library(&runtime).unwrap();
    let loaded = crate::runtime::loaded_from("onnxruntime.dll").unwrap();
    assert!(
        crate::runtime::is_ours(&runtime, "onnxruntime.dll"),
        "{}",
        loaded.display()
    );
}

/// Windows 11 keeps an older onnxruntime.dll in System32. Something else in the process loading it
/// by name, before speaker separation first runs, made sherpa-onnx refuse to load until a restart.
#[test]
#[ignore = "needs LOKALSCHRIFT_RUNTIME, and loads libraries into the process"]
fn loading_onnxruntime_from_system32_by_name_still_gets_our_copy() {
    use windows_sys::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    let runtime = crate::runtime::runtime_dir().unwrap();
    crate::runtime::prepare(&runtime).unwrap();
    let name = crate::wide("onnxruntime.dll");
    // SAFETY: `name` is NUL-terminated, and the module stays loaded with the process.
    let module = unsafe {
        LoadLibraryExW(
            name.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    };
    assert!(!module.is_null());
    assert!(crate::runtime::is_ours(&runtime, "onnxruntime.dll"));
    let _library = crate::diarize::load_library(&runtime).unwrap();
}

/// Whisper takes a meeting's turns whatever their length. Needs the Whisper model in
/// LOKALSCHRIFT_MODELS and LOKALSCHRIFT_DEVICE (NPU by default).
#[test]
#[ignore = "needs the Whisper model in LOKALSCHRIFT_MODELS and a device to run it on"]
fn whisper_takes_turns_of_any_length() {
    let runtime = crate::runtime::runtime_dir().unwrap();
    crate::runtime::prepare(&runtime).unwrap();
    let models = PathBuf::from(std::env::var("LOKALSCHRIFT_MODELS").unwrap());
    let device = std::env::var("LOKALSCHRIFT_DEVICE").unwrap_or_else(|_| "NPU".to_string());
    let folder = crate::whisper::model_folder(&models, &mut |_, _| {}).unwrap();
    let mut whisper =
        crate::whisper::Whisper::load(&runtime, &folder, &device, &temp_dir().join("cache"))
            .unwrap();
    for seconds in [5, 29, 31, 45, 90] {
        // Noise that rises and falls four times a second, so it counts as speech.
        let audio: Vec<f32> = (0..seconds * 16_000)
            .map(|i| {
                let noise = ((i as u64).wrapping_mul(2_654_435_761) % 2001) as f32 / 1000.0 - 1.0;
                let envelope = (std::f32::consts::PI * i as f32 * 4.0 / 16_000.0)
                    .sin()
                    .abs();
                0.1 * noise * envelope
            })
            .collect();
        let result = whisper.transcribe(&audio);
        println!("{seconds}s: {:?}", result.as_ref().map(|t| t.duration));
        result.unwrap();
    }
}
