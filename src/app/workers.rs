//! The threads that each own a model: speech recognition, meeting processing with speaker
//! separation, and the language model. Each takes one job at a time from its queue, so a slow job
//! waits there instead of holding up the controller or the window.

use super::*;

/// Requests to the thread that owns the speech model. Dictation always goes first.
pub(super) enum SpeechJob {
    Dictation(Vec<f32>),
    Meeting(Vec<f32>, Sender<Result<String>>),
    /// A stretch of a meeting across speakers, written as phrases with their times. Only Whisper
    /// gives times.
    MeetingPhrases(Vec<f32>, Sender<Result<Vec<Phrase>>>),
    /// Load the speech model chosen in Settings, in place of the one in use.
    Reload,
}

pub(super) fn download_status(what: &str, done: u64, total: u64) -> String {
    format!(
        "{what} wird heruntergeladen: {} %",
        done * 100 / total.max(1)
    )
}

/// A meeting's part of the speech model's queue, answered in the order it came.
enum MeetingWork {
    Turn(Vec<f32>, Sender<Result<String>>),
    Phrases(Vec<f32>, Sender<Result<Vec<Phrase>>>),
}

/// How to process a meeting, read before processing starts. In a function of its own because a lock
/// taken inside the call to process a meeting would stay held until the call ends, which can be many
/// minutes, and the window can't open or show anything without it.
fn meeting_options(shared: &Shared, job: &MeetingJob) -> crate::pipeline::Options {
    crate::pipeline::Options {
        num_speakers: job.num_speakers,
        require_complete: job.require_complete,
        want_voices: recognizes_voices(&shared.store()),
    }
}

/// The speech model thread. Recordings made while the model is still loading wait in the queue,
/// so nothing is lost.
pub(super) fn speech_thread(
    shared: Arc<Shared>,
    jobs: Receiver<SpeechJob>,
    forced_device: Option<String>,
) {
    let events = shared.events.clone();
    let load = |shared: &Shared| -> Option<Recognizer> {
        // A panic while loading would end this thread, and every dictation after it would wait forever.
        match guarded(|| load_recognizer(shared, forced_device.clone())) {
            Ok(model) => {
                crate::log::info(&format!("speech model ready on {}", model.device()));
                let _ = events.send(Event::Loaded(model.device().to_string()));
                Some(model)
            }
            Err(error) => {
                crate::log::error(&format!("could not load the speech model: {error}"));
                let _ = events.send(Event::LoadFailed(error.to_string()));
                None
            }
        }
    };
    let mut speech = load(&shared);
    // Parakeet beside Whisper, for a meeting's short turns. Loaded the first time one comes, and
    // `Some(None)` once that failed, so it isn't tried for every turn after.
    let mut short_turns: Option<Option<Speech>> = None;

    let mut dictation: VecDeque<Vec<f32>> = VecDeque::new();
    let mut meeting: VecDeque<MeetingWork> = VecDeque::new();
    // Queue a job, or say that the model is to be loaded again.
    let take = |job: SpeechJob,
                dictation: &mut VecDeque<Vec<f32>>,
                meeting: &mut VecDeque<_>|
     -> bool {
        match job {
            SpeechJob::Dictation(audio) => dictation.push_back(audio),
            SpeechJob::Meeting(audio, reply) => meeting.push_back(MeetingWork::Turn(audio, reply)),
            SpeechJob::MeetingPhrases(audio, reply) => {
                meeting.push_back(MeetingWork::Phrases(audio, reply))
            }
            SpeechJob::Reload => return true,
        }
        false
    };
    loop {
        let mut reload = false;
        if dictation.is_empty() && meeting.is_empty() {
            let Ok(job) = jobs.recv() else { return };
            reload |= take(job, &mut dictation, &mut meeting);
        }
        while let Ok(job) = jobs.try_recv() {
            reload |= take(job, &mut dictation, &mut meeting);
        }
        if reload {
            // The old model's memory goes first, as both aren't needed at once. What waits meanwhile
            // stays in the queue.
            drop(speech.take());
            short_turns = None;
            speech = load(&shared);
            continue;
        }
        if let Some(audio) = dictation.pop_front() {
            let Some(model) = speech.as_mut() else {
                continue;
            };
            match guarded(|| model.transcribe(&audio)) {
                Ok(result) => {
                    let audio_seconds = audio.len() as f64 / SAMPLE_RATE as f64;
                    let process_seconds = result.duration.as_secs_f64();
                    crate::log::info(&format!(
                        "{audio_seconds:.1}s of audio took {process_seconds:.2}s"
                    ));
                    let _ = events.send(Event::Transcribed {
                        text: result.text,
                        audio_seconds,
                        process_seconds,
                        device: model.device().to_string(),
                    });
                }
                Err(error) => {
                    crate::log::error(&format!("transcription failed: {error}"));
                    let _ = events.send(Event::TranscribeFailed(error.to_string()));
                }
            }
        } else if let Some(work) = meeting.pop_front() {
            match work {
                MeetingWork::Phrases(audio, reply) => {
                    let _ = reply.send(meeting_phrases(speech.as_mut(), &audio));
                }
                MeetingWork::Turn(audio, reply) => {
                    let whisper = matches!(speech, Some(Recognizer::Whisper(_)));
                    let parakeet = if goes_to_parakeet(whisper, audio.len()) {
                        short_turns
                            .get_or_insert_with(|| load_short_turn_model(&shared))
                            .as_mut()
                    } else {
                        None
                    };
                    let result = match (parakeet, speech.as_mut()) {
                        (Some(model), _) => guarded(|| model.transcribe(&audio)).map(|t| t.text),
                        (None, Some(model)) => guarded(|| model.transcribe(&audio)).map(|t| t.text),
                        (None, None) => Err(anyhow::anyhow!(
                            "die Spracherkennung konnte nicht geladen werden"
                        )),
                    };
                    let _ = reply.send(result);
                }
            }
        }
    }
}

/// A stretch of a meeting as phrases with their times, which only Whisper gives.
fn meeting_phrases(speech: Option<&mut Recognizer>, audio: &[f32]) -> Result<Vec<Phrase>> {
    match speech {
        Some(Recognizer::Whisper(model)) => guarded(|| model.transcribe_phrases(audio)),
        // Settings changed to Parakeet since this meeting started.
        Some(Recognizer::Parakeet(_)) => Err(anyhow::anyhow!(
            "Das Zuordnen nach dem Schreiben braucht Whisper, inzwischen ist aber Parakeet gewählt. Versuche es noch einmal"
        )),
        None => Err(anyhow::anyhow!(
            "die Spracherkennung konnte nicht geladen werden"
        )),
    }
}

/// A meeting's turns shorter than this go to Parakeet when Whisper is the chosen model. Whisper
/// takes about six times as long, and short turns are where it most often writes something for a
/// cough or a breath.
pub(super) const SHORT_TURN_SECONDS: f64 = 5.0;

/// Whether a meeting turn of `samples` goes to Parakeet in place of the chosen model.
pub(super) fn goes_to_parakeet(whisper_chosen: bool, samples: usize) -> bool {
    whisper_chosen && (samples as f64) < SHORT_TURN_SECONDS * SAMPLE_RATE as f64
}

/// Parakeet on the CPU, for a meeting's short turns while Whisper is the chosen model. Only if it's
/// already downloaded, so that choosing Whisper never starts a download of its own, and on the CPU,
/// where a few seconds of audio take a fraction of a second and the NPU stays Whisper's. Without it,
/// Whisper does those turns too.
fn load_short_turn_model(shared: &Shared) -> Option<Speech> {
    if !SPEECH_BASE
        .iter()
        .all(|name| manifest::SPEECH.has(&shared.models_dir, name))
    {
        crate::log::info("Parakeet isn't downloaded, so Whisper does short meeting turns too");
        return None;
    }
    let loaded = guarded(|| {
        let mut folder = PathBuf::new();
        for name in SPEECH_BASE {
            folder = manifest::SPEECH.fetch(&shared.models_dir, name, &mut |_, _| {})?;
        }
        Speech::load(&folder, "CPU", &shared.data_dir.join("ov_cache"))
    });
    match loaded {
        Ok(model) => {
            crate::log::info("Parakeet ready on the CPU for short meeting turns");
            Some(model)
        }
        Err(_) => {
            // Only that it happened: the message can hold the models' folder, with the user's name.
            crate::log::warn("couldn't load Parakeet for short meeting turns, Whisper does them");
            None
        }
    }
}

/// Get the chosen speech model if it isn't here yet, and load it on the NPU, or the CPU if that fails.
fn load_recognizer(shared: &Shared, forced_device: Option<String>) -> Result<Recognizer> {
    let events = shared.events.clone();
    let device = forced_device.unwrap_or_else(speech::best_device);
    let chosen = chosen_speech_model(&shared.store());
    let mut report = |done: u64, total: u64| {
        let _ = events.send(Event::LoadProgress(download_status(
            "Spracherkennung",
            done,
            total,
        )));
    };
    let cache = shared.data_dir.join("ov_cache");
    if chosen.key == "whisper" {
        let folder = crate::whisper::model_folder(&shared.models_dir, &mut report)?;
        let _ = events.send(Event::LoadProgress(
            "Whisper wird eingerichtet, beim ersten Mal einige Minuten…".to_string(),
        ));
        return on_device_or_cpu(&device, |device| {
            crate::whisper::Whisper::load(&shared.runtime_dir, &folder, device, &cache)
        })
        .map(Recognizer::Whisper);
    }
    let mut folder = PathBuf::new();
    for name in SPEECH_BASE {
        folder = manifest::SPEECH.fetch(&shared.models_dir, name, &mut report)?;
    }
    if device == "NPU" {
        for name in SPEECH_NPU {
            folder = manifest::SPEECH.fetch(&shared.models_dir, name, &mut report)?;
        }
    }
    on_device_or_cpu(&device, |device| Speech::load(&folder, device, &cache))
        .map(Recognizer::Parakeet)
}

/// Load a model on `device`, or on the CPU if it can't be used there.
fn on_device_or_cpu<T>(device: &str, load: impl Fn(&str) -> Result<T>) -> Result<T> {
    match load(device) {
        Err(error) if device != "CPU" => {
            crate::log::error(&format!("couldn't use {device}, using the CPU: {error}"));
            load("CPU")
        }
        result => result,
    }
}

pub(super) struct MeetingJob {
    pub(super) id: i64,
    pub(super) import_path: Option<String>,
    pub(super) num_speakers: Option<i64>,
    pub(super) require_complete: bool,
}

pub(super) fn meeting_thread(
    shared: Arc<Shared>,
    jobs: Receiver<MeetingJob>,
    speech: Sender<SpeechJob>,
) {
    let events = shared.events.clone();
    let mut diarizer: Option<Diarizer> = None;
    while let Ok(job) = jobs.recv() {
        let id = job.id;
        let progress_events = events.clone();
        let mut progress = move |message: String| {
            let _ = progress_events.send(Event::MeetingProgress(id, message));
        };
        let result = guarded(|| -> Result<crate::pipeline::Processed> {
            let directory = shared.meeting_dir(id);
            let track = directory.join(SYSTEM_FILE);
            if let Some(path) = job.import_path.as_ref().filter(|_| !track.exists()) {
                progress("Datei wird gelesen…".to_string());
                std::fs::create_dir_all(&directory)?;
                decode_to_track(Path::new(path), &track, &shared.keys.audio)?;
            }
            // Read for each meeting, so that a change in Settings applies from the next one.
            let chosen = chosen_speaker_model(&shared.store());
            if diarizer.as_ref().is_none_or(|d| d.model_key != chosen.key) {
                progress("Sprechertrennung wird geladen…".to_string());
                // The old model's memory goes first, as both aren't needed at once.
                diarizer = None;
                let mut report = |done: u64, total: u64| {
                    progress(download_status("Sprechermodell", done, total));
                };
                diarizer = Some(Diarizer::load(
                    &shared.runtime_dir,
                    &shared.models_dir,
                    chosen,
                    &mut report,
                )?);
                crate::log::info(&format!("speaker model: {}", chosen.key));
            }
            let model = diarizer
                .as_mut()
                .context("die Sprechertrennung ist nicht geladen")?;
            let mut transcribe = |audio: Vec<f32>| -> Result<String> {
                let (reply, answer) = mpsc::channel();
                speech
                    .send(SpeechJob::Meeting(audio, reply))
                    .context("die Spracherkennung wurde beendet")?;
                answer.recv().context("die Spracherkennung wurde beendet")?
            };
            let mut write = |audio: Vec<f32>| -> Result<Vec<Phrase>> {
                let (reply, answer) = mpsc::channel();
                speech
                    .send(SpeechJob::MeetingPhrases(audio, reply))
                    .context("die Spracherkennung wurde beendet")?;
                answer.recv().context("die Spracherkennung wurde beendet")?
            };
            let options = meeting_options(&shared, &job);
            // Read for each meeting, in a lock of its own, as the options are.
            let written_first = meetings_written_first(&shared.store());
            if written_first {
                crate::log::info("meeting written first, then given to speakers");
            }
            process_meeting_with(
                &directory,
                model,
                if written_first {
                    Transcriber::Phrases(&mut write)
                } else {
                    Transcriber::Turns(&mut transcribe)
                },
                &mut progress,
                &shared.keys.audio,
                options,
            )
        });
        let _ = match result {
            Ok(processed) => events.send(Event::MeetingDone {
                id,
                utterances: processed.utterances,
                voices: processed.voices,
                model: diarizer.as_ref().map_or("", |d| d.model_key),
            }),
            Err(error) => {
                // Only the kind of error: its message can hold file names.
                crate::log::error(&format!("meeting {id} failed"));
                events.send(Event::MeetingFailed(id, error.to_string()))
            }
        };
    }
}

/// Work for the thread that owns the language model.
pub(super) enum LlmJob {
    Summarize(i64, Vec<String>),
    Polish(Dictation),
    /// Only look at whether the model should be in memory, after a change of setting.
    Settle,
}

fn load_language_model(shared: &Shared, report: &mut dyn FnMut(u64, u64)) -> Result<Summarizer> {
    let folder = manifest::LLM.fetch_all(&shared.models_dir, report)?;
    let device = speech::best_device();
    Summarizer::new(
        &shared.runtime_dir,
        &folder,
        &shared.data_dir.join("llm_cache"),
        &device,
    )
}

/// Does one job at a time with the language model. It stays in memory while dictation is being
/// rewritten, as loading it for each dictation would take too long, and is freed otherwise.
pub(super) fn llm_thread(shared: Arc<Shared>, jobs: Receiver<LlmJob>) {
    let events = shared.events.clone();
    let mut model: Option<Summarizer> = None;
    while let Ok(job) = jobs.recv() {
        let (id, lines) = match job {
            LlmJob::Settle => {
                settle_language_model(&shared, &mut model);
                continue;
            }
            LlmJob::Polish(dictation) => {
                let rewritten = guarded(|| match model.as_mut() {
                    Some(model) => model.polish(&dictation.text),
                    None => Ok(None),
                })
                .unwrap_or_else(|error| {
                    // OpenVINO's status, or Lokalschrift's own text. Nothing here quotes the dictation.
                    crate::log::warn(&format!("rewriting a dictation failed: {error}"));
                    None
                });
                if rewritten.is_none() {
                    crate::log::info("a dictation stayed as spoken");
                }
                let _ = events.send(Event::Polished {
                    dictation,
                    rewritten,
                });
                settle_language_model(&shared, &mut model);
                continue;
            }
            LlmJob::Summarize(id, lines) => (id, lines),
        };
        // A summary can take minutes, and a dictation shouldn't wait for it.
        shared.polish_ready.store(false, Ordering::Relaxed);
        let progress_events = events.clone();
        let mut progress = move |message: &str| {
            let _ = progress_events.send(Event::SummaryProgress(id, message.to_string()));
        };
        let started = Instant::now();
        let result = guarded(|| -> Result<String> {
            // Read for each summary, so that a change in Settings applies straight away.
            let engine = summary_engine(&shared.store());
            match engine {
                SummaryEngine::Claude => {
                    return crate::claude::summarize(
                        &lines,
                        Some(shared.runtime_dir.as_path()),
                        &mut progress,
                    );
                }
                SummaryEngine::Server => {
                    let server = server_settings(&shared.store());
                    return crate::llm_server::summarize(&lines, &server, &mut progress);
                }
                SummaryEngine::Here => {}
            }
            if model.is_none() {
                progress("Sprachmodell wird geladen…");
                let progress_events = events.clone();
                let mut report = |done: u64, total: u64| {
                    let message = download_status("Sprachmodell", done, total);
                    let _ = progress_events.send(Event::SummaryProgress(id, message));
                };
                model = Some(load_language_model(&shared, &mut report)?);
            }
            model
                .as_mut()
                .context("das Sprachmodell ist nicht geladen")?
                .summarize(&lines, &mut progress)
        });
        let _ = match result {
            Ok(text) => {
                crate::log::info(&format!(
                    "summary took {:.0}s",
                    started.elapsed().as_secs_f64()
                ));
                events.send(Event::SummaryDone(id, text))
            }
            Err(error) => {
                crate::log::error(&format!("summary of meeting {id} failed"));
                events.send(Event::SummaryFailed(id, error.to_string()))
            }
        };
        settle_language_model(&shared, &mut model);
    }
}

/// Load or free the language model to suit the setting, and say whether it's ready for dictation.
fn settle_language_model(shared: &Shared, model: &mut Option<Summarizer>) {
    if !polishes_dictation(&shared.store()) {
        *model = None;
        shared.polish_ready.store(false, Ordering::Relaxed);
        return;
    }
    if model.is_none() {
        shared.polish_ready.store(false, Ordering::Relaxed);
        let mut report = |done: u64, total: u64| {
            let status = download_status("Sprachmodell", done, total);
            shell::send(Command::Tooltip(format!("Lokalschrift: {status}")));
        };
        match guarded(|| load_language_model(shared, &mut report)) {
            Ok(loaded) => {
                crate::log::info("language model ready for rewriting dictation");
                *model = Some(loaded);
            }
            Err(error) => {
                crate::log::warn("couldn't load the language model for rewriting dictation");
                shell::send(Command::Notify(format!(
                    "Das Diktat bleibt wie gesprochen, weil das Sprachmodell nicht geladen werden konnte: {error}"
                )));
            }
        }
    }
    shared
        .polish_ready
        .store(model.is_some(), Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::temp_dir;

    #[test]
    fn reading_a_meetings_options_doesnt_keep_the_database_locked() {
        let shared = shared_for_tests(&temp_dir());
        let job = MeetingJob {
            id: 1,
            import_path: None,
            num_speakers: Some(2),
            require_complete: true,
        };
        let options = meeting_options(&shared, &job);
        assert!(!options.want_voices);
        assert_eq!(options.num_speakers, Some(2));
        assert!(options.require_complete);
        assert!(
            shared.store.try_lock().is_ok(),
            "processing a meeting would keep the window from opening"
        );
    }

    #[test]
    fn short_meeting_turns_go_to_parakeet_only_while_whisper_is_chosen() {
        let seconds = |s: f64| (s * SAMPLE_RATE as f64) as usize;
        assert!(goes_to_parakeet(true, seconds(0.4)));
        assert!(goes_to_parakeet(true, seconds(4.9)));
        assert!(!goes_to_parakeet(true, seconds(5.0)));
        assert!(!goes_to_parakeet(true, seconds(30.0)));
        // Parakeet chosen: it does every turn anyway.
        assert!(!goes_to_parakeet(false, seconds(1.0)));
    }
}
