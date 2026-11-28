//! Tries the speech and language models on files, for comparing with earlier versions.
//! Usage: model_check speech <file.f32> | model_check summary <transcript.txt>
//!        model_check meeting <recording> [speakers] | model_check decode <recording>
//!        model_check speakers <recording> [threshold] [speakers]
//!        model_check sessions | model_check watch <seconds> | model_check listen <seconds>
//!        model_check queue <speaker model> <recording> | model_check claude <made-up transcript.txt>
//!        model_check polish <made-up dictations.txt> | model_check hello
//!        model_check voices <recording>
//!        model_check recognize <recording> [<second recording>]
//!        model_check compare <recording> <recording>
//!        model_check recognize-call <mic> <system audio> <second mic> <second system audio>
//!        model_check voice-status none
//!        model_check measure <folder>: see docs/measuring-speakers.md
//!        model_check transcribe-list <list of recordings>: LOKALSCHRIFT_SPEECH_MODEL chooses parakeet or whisper
//!        model_check phrases <folder> [language]: see docs/measuring-speakers.md
//! `meeting` runs a whole import and prints only timings and counts, never what was said.
//! Models come from Lokalschrift's data folder, and the runtime from LOKALSCHRIFT_RUNTIME.

use anyhow::{Context, Result};
use lokalschrift::meetings::SYSTEM_FILE;
use lokalschrift::models::{SEGMENTATION_FILE, SPEECH_BASE, SPEECH_NPU, manifest};
use lokalschrift::secure::DATABASE_FILE;
use std::path::Path;
use std::time::Instant;

/// LOKALSCHRIFT_SPEAKER_MODEL chooses a model by its key. LOKALSCHRIFT_EMBEDDING also tries a file with that model's
/// settings, including one Lokalschrift doesn't offer.
fn load_diarizer(runtime: &Path, models: &Path) -> Result<lokalschrift::diarize::Diarizer> {
    let key = std::env::var("LOKALSCHRIFT_SPEAKER_MODEL").unwrap_or_default();
    let model = lokalschrift::models::speaker_model(&key);
    match std::env::var_os("LOKALSCHRIFT_EMBEDDING") {
        Some(file) => {
            let folder = manifest::SEGMENTATION.fetch(models, SEGMENTATION_FILE, &mut |_, _| {})?;
            let segmentation = folder.join(SEGMENTATION_FILE);
            lokalschrift::diarize::Diarizer::new(runtime, &segmentation, Path::new(&file), model)
        }
        None => lokalschrift::diarize::Diarizer::load(runtime, models, model, &mut |_, _| {}),
    }
}

/// Made-up text in place of the speech model, different each time so that nothing counts as an echo, and
/// with words enough for its length to count as real speech.
fn stand_in(audio: &[f32], said: &mut usize) -> String {
    *said += 1;
    let seconds = audio.len() as f64 / 16_000.0;
    let count = ((seconds * 2.0).ceil() as usize).max(lokalschrift::meetings::MIN_WORDS_OF_SPEECH);
    (0..count)
        .map(|word| format!("w{said}x{word}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The speech model LOKALSCHRIFT_SPEECH_MODEL names, Parakeet by default.
fn load_recognizer(
    runtime: &Path,
    models: &Path,
    device: &str,
    data: &Path,
) -> Result<lokalschrift::speech::Recognizer> {
    let key = std::env::var("LOKALSCHRIFT_SPEECH_MODEL").unwrap_or_default();
    if lokalschrift::models::speech_model(&key).key == "whisper" {
        let folder = lokalschrift::whisper::model_folder(models, &mut |_, _| {})?;
        let model =
            lokalschrift::whisper::Whisper::load(runtime, &folder, device, &data.join("ov_cache"))?;
        return Ok(lokalschrift::speech::Recognizer::Whisper(model));
    }
    Ok(lokalschrift::speech::Recognizer::Parakeet(load_speech(
        models, device, data,
    )?))
}

fn load_speech(models: &Path, device: &str, data: &Path) -> Result<lokalschrift::speech::Speech> {
    let mut folder = std::path::PathBuf::new();
    for name in SPEECH_BASE.iter().chain(&SPEECH_NPU) {
        folder = manifest::SPEECH.fetch(models, name, &mut |_, _| {})?;
    }
    lokalschrift::speech::Speech::load(&folder, device, &data.join("ov_cache"))
}

/// Go through recognizing voices as two meetings would, without the speech model: name everyone in the
/// recording's first half, and see who the second half suggests. Prints only numbers and those names,
/// and everything is in a temporary folder that's gone afterwards.
fn recognize(input: &str, other: Option<&String>, runtime: &Path, models: &Path) -> Result<()> {
    let audio = decoded(input)?;
    let other = other.map(|path| decoded(path)).transpose()?;
    let mut diarizer = load_diarizer(runtime, models)?;
    let key = [9; 32];
    let folder =
        std::env::temp_dir().join(format!("lokalschrift-recognize-{}", std::process::id()));
    let result = (|| -> Result<()> {
        let mut store = lokalschrift::store::Store::open(&folder.join(DATABASE_FILE), &key)?;
        // A second recording, or else the second half of the first.
        let (first, second) = match &other {
            Some(other) => (audio.as_slice(), other.as_slice()),
            None => audio.split_at(audio.len() / 2),
        };
        for (number, part) in [first, second].into_iter().enumerate() {
            let directory = folder.join(number.to_string());
            std::fs::create_dir_all(&directory)?;
            let mut writer = lokalschrift::secure::AudioWriter::create(
                &directory.join(lokalschrift::meetings::SYSTEM_FILE),
                &key,
            )?;
            writer.write_samples(part)?;
            writer.close()?;
            let mut said = 0;
            let processed = lokalschrift::pipeline::process_meeting(
                &directory,
                &mut diarizer,
                &mut |audio| Ok(stand_in(&audio, &mut said)),
                &mut |_| {},
                &key,
                lokalschrift::pipeline::Options {
                    want_voices: true,
                    ..Default::default()
                },
            )?;
            let id = store.create_meeting("check", "queued", None, None)?;
            store.set_meeting_voices(id, diarizer.model_key, &processed.voices)?;
            for voice in &processed.voices {
                println!(
                    "half {}: speaker {}, {:.0}s",
                    number + 1,
                    voice.speaker,
                    voice.seconds
                );
                if number == 0 {
                    let name = format!("Person {}", voice.speaker);
                    store.remember_voice(id, &voice.speaker, &name)?;
                }
            }
            for suggestion in store.voice_suggestions(id)? {
                println!(
                    "half {}: speaker {} sounds like {}",
                    number + 1,
                    suggestion.speaker,
                    suggestion.name
                );
            }
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&folder);
    result
}

/// The recording as samples, through the same steps as an import. Its temporary file is gone
/// afterwards however this goes, since the key here is no secret.
fn decoded(input: &str) -> Result<Vec<f32>> {
    let key = [9; 32];
    let directory = std::env::temp_dir().join(format!("lokalschrift-check-{}", std::process::id()));
    std::fs::create_dir_all(&directory)?;
    let track = directory.join(SYSTEM_FILE);
    let result = lokalschrift::import::decode_to_track(Path::new(input), &track, &key)
        .and_then(|()| lokalschrift::secure::read_audio(&track, &key, true));
    let _ = std::fs::remove_dir_all(&directory);
    result
}

/// How well speakers are separated and recognized in recordings with a known answer. Prints only numbers,
/// and only for the folder's recordings. See docs/measuring-speakers.md.
fn measure(folder: &str, runtime: &Path, models: &Path) -> Result<()> {
    use lokalschrift::measure::{
        Suggestions, compare_turns, count_suggestions, leave_each_out, main_person, read_turns,
        remembered, utterances_from_words,
    };
    let folder = Path::new(folder);
    let plan = std::fs::read_to_string(folder.join("plan.txt")).context("plan.txt")?;
    let mut diarizer = load_diarizer(runtime, models)?;
    let at_least = lokalschrift::models::speaker_model(diarizer.model_key).recognize_voice;
    println!("model {}", diarizer.model_key);
    let (mut learned, mut checked) = (Vec::new(), Vec::new());
    let (mut total_right, mut count) = (0.0, 0);
    for line in plan.lines() {
        let Some((role, name)) = line.trim().split_once(' ') else {
            continue;
        };
        let name = name.trim();
        anyhow::ensure!(
            role == "learn" || role == "check",
            "plan.txt: {role} is neither learn nor check"
        );
        let audio = decoded(
            &folder
                .join("audio")
                .join(format!("{name}.wav"))
                .to_string_lossy(),
        )?;
        let truth = read_turns(&std::fs::read_to_string(
            folder.join("turns").join(format!("{name}.txt")),
        )?);
        let started = Instant::now();
        let turns = diarizer.turns(&audio, None, &mut |_| {})?;
        let took = started.elapsed().as_secs_f64();
        let result = compare_turns(&truth, &turns);
        println!(
            "{name}: {} people, {} speakers, {:.1} % right, {:.1} % to the wrong one, {:.1} % given to nobody, took {took:.0} s",
            result.people,
            result.speakers,
            result.right * 100.0,
            result.wrong * 100.0,
            result.unassigned * 100.0
        );
        total_right += result.right;
        count += 1;
        // Prints as Lokalschrift makes them, if there's something to tell real speech by.
        let words = folder.join("words").join(format!("{name}.txt"));
        let heard = match std::fs::read_to_string(words) {
            Ok(words) => lokalschrift::meetings::real_speech(&utterances_from_words(
                &turns,
                &read_turns(&words),
            )),
            Err(_) => turns
                .iter()
                .filter(|turn| turn.speaker != lokalschrift::meetings::UNASSIGNED)
                .cloned()
                .collect(),
        };
        let voices =
            diarizer.voice_prints(&audio, &heard, lokalschrift::diarize::VOICE_PRINT_SECONDS)?;
        let people = main_person(&truth, &turns);
        if role == "learn" {
            learned.push((voices, people));
        } else {
            checked.push((voices, people));
        }
    }
    println!(
        "mean {:.1} % right",
        total_right / f64::from(count.max(1)) * 100.0
    );
    let known = remembered(&learned);
    let mut counts = Suggestions::default();
    for (voices, people) in &checked {
        counts.add(count_suggestions(voices, people, &known, at_least));
    }
    println!("suggestions: {counts:?}");
    println!(
        "each person left out: {:?}",
        leave_each_out(&checked, &known, at_least)
    );
    Ok(())
}

fn meeting(
    input: &str,
    speakers: Option<i64>,
    runtime: &Path,
    models: &Path,
    device: &str,
    data: &Path,
) -> Result<()> {
    // A fresh folder each time, so that this can't pick up a recording from a run that stopped early.
    let directory =
        std::env::temp_dir().join(format!("lokalschrift-meeting-{}", std::process::id()));
    std::fs::create_dir_all(&directory)?;
    let result = meeting_in(input, &directory, speakers, runtime, models, device, data);
    let _ = std::fs::remove_dir_all(&directory);
    result
}

fn meeting_in(
    input: &str,
    directory: &Path,
    speakers: Option<i64>,
    runtime: &Path,
    models: &Path,
    device: &str,
    data: &Path,
) -> Result<()> {
    let key: [u8; 32] = [9; 32];
    let track = directory.join(SYSTEM_FILE);
    let started = Instant::now();
    let stamp = |what: &str| println!("[{:.0}s] {what}", started.elapsed().as_secs_f64());

    lokalschrift::import::decode_to_track(Path::new(input), &track, &key)?;
    stamp("decoded");
    let mut diarizer = load_diarizer(runtime, models)?;
    let mut speech = load_speech(models, device, data)?;
    stamp("models loaded");

    let mut last = String::new();
    let mut transcribed = 0.0;
    let utterances = lokalschrift::pipeline::process_meeting(
        directory,
        &mut diarizer,
        &mut |audio| {
            transcribed += audio.len() as f64 / 16_000.0;
            Ok(speech.transcribe(&audio)?.text)
        },
        // Progress holds percentages and turn counts, nothing that was said.
        &mut |message: String| {
            // One line per 10%, or per 100 turns: drop the last digit of the number in the message.
            let key = message
                .trim_end_matches('%')
                .split(" of ")
                .next()
                .unwrap_or("");
            let mut chars = key.chars();
            chars.next_back();
            let key = chars.as_str().to_string();
            if key != last {
                println!("[{:.0}s] {message}", started.elapsed().as_secs_f64());
                last = key;
            }
        },
        &key,
        lokalschrift::pipeline::Options {
            num_speakers: speakers,
            ..Default::default()
        },
    )?
    .utterances;
    let mut people: Vec<&str> = utterances.iter().map(|u| u.speaker.as_str()).collect();
    people.sort_unstable();
    people.dedup();
    let characters: usize = utterances.iter().map(|u| u.text.chars().count()).sum();
    stamp("finished");
    println!(
        "{} utterances, {} speakers, {transcribed:.0}s of speech, {characters} characters",
        utterances.len(),
        people.len(),
    );
    Ok(())
}

/// Prints how much each speaker the clustering found talks, and nothing that was said.
fn speakers(
    input: &str,
    threshold: Option<f32>,
    count: Option<i64>,
    runtime: &Path,
    models: &Path,
) -> Result<()> {
    let audio = decoded(input)?;
    let mut diarizer = load_diarizer(runtime, models)?;
    if let Some(threshold) = threshold {
        diarizer.set_threshold(threshold);
    }
    let started = Instant::now();
    let turns = diarizer.segments(&audio, count, &mut |_| {})?;
    let mut totals: std::collections::HashMap<&str, f64> = Default::default();
    for turn in &turns {
        *totals.entry(&turn.speaker).or_default() += turn.end - turn.start;
    }
    let mut seconds: Vec<f64> = totals.values().copied().collect();
    seconds.sort_by(|a, b| b.total_cmp(a));
    let rounded: Vec<i64> = seconds.iter().map(|s| *s as i64).collect();
    println!(
        "threshold {threshold:?} count {count:?}: {} speakers in {} turns, {:.0}s of speech, took {:.0}s; seconds per speaker {rounded:?}",
        seconds.len(),
        turns.len(),
        seconds.iter().sum::<f64>(),
        started.elapsed().as_secs_f64(),
    );
    let kept = lokalschrift::meetings::set_fragments_aside(
        &turns,
        lokalschrift::meetings::MIN_SPEAKER_SECONDS,
    );
    let prints =
        diarizer.voice_prints(&audio, &kept, lokalschrift::diarize::VOICE_PRINT_SECONDS)?;
    println!(
        "{} voice prints, {:.0}s in total",
        prints.len(),
        started.elapsed().as_secs_f64()
    );
    for same_voice in [0.2, 0.3, 0.4, 0.5, 0.55, 0.6, 0.65, 0.7, 0.75, 0.8] {
        let names = lokalschrift::meetings::merge_by_voice(&prints, same_voice);
        let mut merged: std::collections::HashMap<&str, f64> = Default::default();
        for print in &prints {
            *merged.entry(names[&print.speaker].as_str()).or_default() += print.seconds;
        }
        let mut seconds: Vec<i64> = merged.values().map(|s| *s as i64).collect();
        seconds.sort_unstable_by(|a, b| b.cmp(a));
        println!(
            "  same voice at {same_voice}: {} people {seconds:?}",
            seconds.len()
        );
    }
    Ok(())
}

/// How well Whisper's phrase times would split a transcript by speaker, against the known words of
/// the recordings in `plan.txt`. Each recording is cut into pieces as Whisper's turns are, and each
/// piece gives its phrases and their times. Prints only numbers, never what was said.
fn phrases(
    folder: &str,
    runtime: &Path,
    models: &Path,
    device: &str,
    data: &Path,
    language: &str,
) -> Result<()> {
    use lokalschrift::audio_math::SAMPLE_RATE;
    use lokalschrift::measure::{read_turns, score_phrases};
    let folder = Path::new(folder);
    let plan = std::fs::read_to_string(folder.join("plan.txt")).context("plan.txt")?;
    let started = Instant::now();
    let whisper_folder = lokalschrift::whisper::model_folder(models, &mut |_, _| {})?;
    let mut whisper = lokalschrift::whisper::Whisper::load(
        runtime,
        &whisper_folder,
        device,
        &data.join("ov_cache"),
    )?;
    whisper.set_timestamps(true)?;
    whisper.set_language(&format!("<|{language}|>"))?;
    println!(
        "Whisper on {} in {:.0} s, language {language}",
        whisper.device,
        started.elapsed().as_secs_f64()
    );
    let (mut total_right, mut count) = (0.0, 0);
    for line in plan.lines() {
        let Some((_, name)) = line.trim().split_once(' ') else {
            continue;
        };
        let name = name.trim();
        let audio = decoded(
            &folder
                .join("audio")
                .join(format!("{name}.wav"))
                .to_string_lossy(),
        )?;
        let words = read_turns(
            &std::fs::read_to_string(folder.join("words").join(format!("{name}.txt")))
                .with_context(|| format!("words/{name}.txt"))?,
        );
        let (mut pieces, mut quiet, mut failed, mut empty, mut odd) = (0, 0, 0, 0, 0);
        let mut found: Vec<(f64, f64)> = Vec::new();
        let mut working = 0.0;
        for piece in lokalschrift::whisper::pieces(&audio) {
            pieces += 1;
            if !lokalschrift::whisper::sounds_like_speech(piece) {
                quiet += 1;
                continue;
            }
            // Where this piece starts, as the pieces are slices of the same audio.
            let offset = (piece.as_ptr().addr() - audio.as_ptr().addr()) / size_of::<f32>();
            let offset = offset as f64 / SAMPLE_RATE as f64;
            let length = piece.len() as f64 / SAMPLE_RATE as f64;
            let begun = Instant::now();
            let result = whisper.phrases(piece);
            working += begun.elapsed().as_secs_f64();
            let list = match result {
                Ok(list) => list,
                Err(error) => {
                    failed += 1;
                    eprintln!("{name}: the piece at {offset:.0} s failed: {error:#}");
                    continue;
                }
            };
            if list.is_empty() {
                empty += 1;
            }
            let mut previous_end = 0.0;
            for phrase in &list {
                // Times that can't be right: backwards, outside the piece, or before the last phrase.
                if phrase.end < phrase.start
                    || phrase.start < -0.05
                    || phrase.end > length + 0.5
                    || phrase.start < previous_end - 0.05
                {
                    odd += 1;
                }
                previous_end = phrase.end;
                let start = phrase.start.clamp(0.0, length);
                let end = phrase.end.clamp(start, length);
                found.push((offset + start, offset + end));
            }
        }
        let score = score_phrases(&found, &words);
        let minutes = audio.len() as f64 / SAMPLE_RATE as f64 / 60.0;
        println!(
            "{name}: {minutes:.0} min, {pieces} pieces ({quiet} not speech, {failed} failed, {empty} without phrases), \
             {} phrases (median {:.1} s, longest {:.1} s), {odd} with impossible times; \
             starts off by {:.2} s median / {:.2} s at 90 %, ends {:.2} s / {:.2} s; \
             {:.1} % of {} words to the right person, {:.1} % in no phrase, {:.1} % of phrases mixed; \
             took {working:.0} s",
            score.phrases,
            score.length.0,
            score.length.1,
            score.start_off.0,
            score.start_off.1,
            score.end_off.0,
            score.end_off.1,
            score.right * 100.0,
            score.words,
            score.missed * 100.0,
            score.mixed * 100.0,
        );
        total_right += score.right;
        count += 1;
    }
    println!(
        "mean {:.1} % of words to the right person",
        total_right / f64::from(count.max(1)) * 100.0
    );
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        // Whether Windows Hello is ready, without asking anyone anything.
        Some("hello") => {
            println!(
                "Windows Hello ready: {}",
                lokalschrift::unlock::hello_available()?
            );
            return Ok(());
        }
        // What's using audio, by program name only.
        Some("sessions") => {
            for (name, capture, teams) in lokalschrift::detect::list()? {
                let what = if capture { "recording" } else { "playing" };
                let teams = if teams { ", counts as Teams" } else { "" };
                println!("{name}: {what}{teams}");
            }
            return Ok(());
        }
        // Chooses a speaker model in Lokalschrift's data, and leaves a file waiting to be imported at the next
        // start, so that the app can be tested without touching its window.
        Some("queue") => {
            let key = args.get(1).context("which speaker model?")?;
            let file = args.get(2).context("which file?")?;
            let data = lokalschrift::data_dir()?;
            std::fs::create_dir_all(&data)?;
            let keys = lokalschrift::secure::load_keys(&data)?;
            let store =
                lokalschrift::store::Store::open(&data.join(DATABASE_FILE), &keys.database)?;
            lokalschrift::settings::choose_speaker_model(&store, key)?;
            lokalschrift::settings::set_hotkey(&store, "Pause")?;
            store.create_meeting("Test", "queued", Some(file), None)?;
            return Ok(());
        }
        // Prints when a Teams meeting starts and ends, for this many seconds.
        Some("watch") => {
            let seconds = args.get(1).context("how many seconds?")?.parse()?;
            let started = Instant::now();
            lokalschrift::detect::start(move |event| {
                println!("[{:.0}s] {event:?}", started.elapsed().as_secs_f64());
            });
            std::thread::sleep(std::time::Duration::from_secs(seconds));
            return Ok(());
        }
        // Holds the microphone open and keeps nothing. Under another program's name, this stands in
        // for that program when testing the detection.
        Some("listen") => {
            let seconds = args.get(1).context("how many seconds?")?.parse()?;
            let mut recorder = lokalschrift::capture::Recorder::new();
            recorder.start()?;
            std::thread::sleep(std::time::Duration::from_secs(seconds));
            recorder.stop();
            return Ok(());
        }
        _ => {}
    }
    let runtime = lokalschrift::runtime::runtime_dir()?;
    lokalschrift::runtime::prepare(&runtime)?;
    let data = lokalschrift::data_dir()?;
    let models = data.join("models");
    let device = lokalschrift::speech::best_device();
    let input = args.get(1).context("a file is needed")?;
    match args.first().map(String::as_str) {
        Some("speech") => {
            let audio: Vec<f32> = std::fs::read(input)?
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .collect();
            let mut speech = load_speech(&models, &device, &data)?;
            for _ in 0..3 {
                let result = speech.transcribe(&audio)?;
                println!(
                    "{device} {:.1}s of audio took {:.3}s",
                    audio.len() as f64 / 16_000.0,
                    result.duration.as_secs_f64()
                );
                println!("{}", result.text);
            }
        }
        Some("summary") => {
            let lines: Vec<String> = std::fs::read_to_string(input)?
                .lines()
                .map(str::to_string)
                .collect();
            let folder = manifest::LLM.fetch_all(&models, &mut |_, _| {})?;
            let started = Instant::now();
            let mut model = lokalschrift::llm::Summarizer::new(
                &runtime,
                &folder,
                &data.join("llm_cache"),
                &device,
            )?;
            println!(
                "loaded on {device} in {:.0}s",
                started.elapsed().as_secs_f64()
            );
            let started = Instant::now();
            let text = model.summarize(&lines, &mut |m| {
                println!("[{:.0}s] {m}", started.elapsed().as_secs_f64())
            })?;
            println!("took {:.0}s\n{text}", started.elapsed().as_secs_f64());
            println!("\nas tasks:");
            for line in lokalschrift::tasks::task_lines(&text) {
                let task = lokalschrift::tasks::parse_task(&line);
                println!("{} | {} | {}", task.who, task.what, task.due);
            }
        }
        Some("decode") => {
            let started = Instant::now();
            let result = decoded(input);
            let elapsed = started.elapsed().as_secs_f64();
            match result {
                Ok(samples) => {
                    println!(
                        "{:.2}s of audio in {elapsed:.2}s",
                        samples.len() as f64 / 16_000.0
                    );
                }
                Err(error) => println!("rejected in {elapsed:.2}s: {error:#}"),
            }
        }
        // Each line of the file is a dictation. Prints what it becomes, so use made-up text.
        Some("polish") => {
            let folder = manifest::LLM.fetch_all(&models, &mut |_, _| {})?;
            let started = Instant::now();
            let mut model = lokalschrift::llm::Summarizer::new(
                &runtime,
                &folder,
                &data.join("llm_cache"),
                &device,
            )?;
            println!(
                "loaded on {device} in {:.1}s",
                started.elapsed().as_secs_f64()
            );
            for line in std::fs::read_to_string(input)?.lines() {
                let started = Instant::now();
                let prompt = lokalschrift::summary::polish_prompt(line);
                let generated =
                    model.generate(&prompt, lokalschrift::summary::POLISH_RESPONSE_TOKENS)?;
                let tokens = generated.tokens;
                let raw = generated.text.clone();
                let polished = lokalschrift::summary::accept_polish(line, &generated);
                println!(
                    "[{:.1}s, {tokens} tokens] {line}
    -> {}",
                    started.elapsed().as_secs_f64(),
                    polished.unwrap_or_else(|| format!("(stays as spoken) {raw:?}"))
                );
            }
        }
        // Through claude -p, so this sends the file to Anthropic. Only use it on made-up text.
        Some("claude") => {
            let lines: Vec<String> = std::fs::read_to_string(input)?
                .lines()
                .map(str::to_string)
                .collect();
            let started = Instant::now();
            let text = lokalschrift::claude::summarize(&lines, Some(&runtime), &mut |message| {
                println!("[{:.0}s] {message}", started.elapsed().as_secs_f64())
            })?;
            println!("took {:.0}s\n{text}", started.elapsed().as_secs_f64());
        }
        // How alike each speaker's voice is between the two halves of a recording, for choosing how
        // alike counts as the same person. Prints only numbers.
        Some("measure") => measure(input, &runtime, &models)?,
        // Whether Whisper's phrase times could split a transcript by speaker. Prints only numbers.
        Some("phrases") => {
            let language = args.get(2).map_or("en", String::as_str);
            phrases(input, &runtime, &models, &device, &data, language)?
        }
        // For comparing speech models on public recordings with a known text: one line per recording,
        // with its length, how long it took, and what the model wrote.
        Some("transcribe-list") => {
            let started = Instant::now();
            let mut model = load_recognizer(&runtime, &models, &device, &data)?;
            eprintln!(
                "loaded on {} in {:.0} s",
                model.device(),
                started.elapsed().as_secs_f64()
            );
            for line in std::fs::read_to_string(input)?
                .lines()
                .filter(|l| !l.trim().is_empty())
            {
                let audio = decoded(line.trim())?;
                let result = model.transcribe(&audio)?;
                println!(
                    "{}\t{:.2}\t{:.3}\t{}",
                    Path::new(line.trim())
                        .file_name()
                        .map(|name| name.to_string_lossy())
                        .unwrap_or_default(),
                    audio.len() as f64 / 16_000.0,
                    result.duration.as_secs_f64(),
                    result.text.replace(char::from(9), " ")
                );
            }
        }
        Some("voices") => {
            let audio = decoded(input)?;
            let mut diarizer = load_diarizer(&runtime, &models)?;
            let (first, second) = audio.split_at(audio.len() / 2);
            let mut prints_of = |part: &[f32]| -> Result<Vec<lokalschrift::meetings::VoicePrint>> {
                let turns = diarizer.turns(part, None, &mut |_| {})?;
                let mut prints = diarizer.voice_prints(
                    part,
                    &turns,
                    lokalschrift::diarize::VOICE_PRINT_SECONDS,
                )?;
                prints.sort_by(|a, b| b.seconds.total_cmp(&a.seconds));
                Ok(prints)
            };
            let (earlier, later) = (prints_of(first)?, prints_of(second)?);
            for voice in &later {
                let row: Vec<String> = earlier
                    .iter()
                    .map(|known| {
                        let alike: f32 = known
                            .print
                            .iter()
                            .zip(&voice.print)
                            .map(|(a, b)| a * b)
                            .sum();
                        format!("{alike:.2}")
                    })
                    .collect();
                println!("{:6.0}s: {}", voice.seconds, row.join(" "));
            }
        }
        Some("recognize") => recognize(input, args.get(2), &runtime, &models)?,
        // How alike the speakers of two recordings are, for choosing how alike counts as one person.
        // Prints only numbers.
        Some("compare") => {
            let other = args.get(2).context("which second recording?")?;
            let mut diarizer = load_diarizer(&runtime, &models)?;
            let mut prints_of = |path: &str| -> Result<Vec<lokalschrift::meetings::VoicePrint>> {
                let audio = decoded(path)?;
                let turns = diarizer.turns(&audio, None, &mut |_| {})?;
                let mut prints = diarizer.voice_prints(
                    &audio,
                    &turns,
                    lokalschrift::diarize::VOICE_PRINT_SECONDS,
                )?;
                prints.sort_by(|a, b| a.speaker.cmp(&b.speaker));
                Ok(prints)
            };
            let (first, second) = (prints_of(input)?, prints_of(other)?);
            println!(
                "model {}: {} speakers, then {}",
                diarizer.model_key,
                first.len(),
                second.len()
            );
            for voice in &second {
                let row: Vec<String> = first
                    .iter()
                    .map(|known| {
                        let alike: f32 = known
                            .print
                            .iter()
                            .zip(&voice.print)
                            .map(|(a, b)| a * b)
                            .sum();
                        format!("{alike:.2}")
                    })
                    .collect();
                println!("{:6.0}s: {}", voice.seconds, row.join(" "));
            }
        }
        // Going through two calls as Lokalschrift does, with microphone and system audio given separately: names
        // everyone in the first, including you, and shows who the second suggests. Prints only numbers
        // and those names.
        Some("recognize-call") => {
            let (system, mic2, system2) = (
                args.get(2).context("the first call's system audio?")?,
                args.get(3).context("the second call's microphone?")?,
                args.get(4).context("the second call's system audio?")?,
            );
            let mut diarizer = load_diarizer(&runtime, &models)?;
            let key = [9; 32];
            let folder =
                std::env::temp_dir().join(format!("lokalschrift-call-{}", std::process::id()));
            let result = (|| -> Result<()> {
                let mut store =
                    lokalschrift::store::Store::open(&folder.join(DATABASE_FILE), &key)?;
                let calls = [
                    (input.as_str(), system.as_str()),
                    (mic2.as_str(), system2.as_str()),
                ];
                for (number, (mic, system)) in calls.into_iter().enumerate() {
                    let directory = folder.join(number.to_string());
                    std::fs::create_dir_all(&directory)?;
                    for (path, file) in [
                        (mic, lokalschrift::meetings::MIC_FILE),
                        (system, lokalschrift::meetings::SYSTEM_FILE),
                    ] {
                        let mut writer =
                            lokalschrift::secure::AudioWriter::create(&directory.join(file), &key)?;
                        writer.write_samples(&decoded(path)?)?;
                        writer.close()?;
                    }
                    // Different text each time, so that nothing counts as an echo.
                    let mut said = 0;
                    let processed = lokalschrift::pipeline::process_meeting(
                        &directory,
                        &mut diarizer,
                        &mut |audio| Ok(stand_in(&audio, &mut said)),
                        &mut |_| {},
                        &key,
                        lokalschrift::pipeline::Options {
                            want_voices: true,
                            ..Default::default()
                        },
                    )?;
                    let id = store.create_meeting("check", "queued", None, None)?;
                    store.set_meeting_voices(id, diarizer.model_key, &processed.voices)?;
                    for voice in &processed.voices {
                        println!(
                            "call {}: speaker {}, {:.0}s",
                            number + 1,
                            voice.speaker,
                            voice.seconds
                        );
                        if number == 0 {
                            let name = format!("Person {}", voice.speaker);
                            store.set_speaker_name(id, &voice.speaker, &name)?;
                            store.remember_voice(id, &voice.speaker, &name)?;
                        }
                    }
                    for suggestion in store.voice_suggestions(id)? {
                        println!(
                            "call {}: speaker {} sounds like {}",
                            number + 1,
                            suggestion.speaker,
                            suggestion.name
                        );
                    }
                }
                Ok(())
            })();
            let _ = std::fs::remove_dir_all(&folder);
            result?;
        }
        // What's known about recognizing voices in a data folder. Prints only numbers: no names, titles
        // or anything said.
        Some("voice-status") => {
            let data = lokalschrift::data_dir()?;
            let keys = lokalschrift::secure::load_keys(&data)?;
            let store =
                lokalschrift::store::Store::open(&data.join(DATABASE_FILE), &keys.database)?;
            println!(
                "recognize on: {}, model chosen now: {}",
                lokalschrift::settings::recognizes_voices(&store),
                lokalschrift::settings::chosen_speaker_model(&store).key
            );
            let rows = store.meeting_voice_rows()?;
            let known = store.known_prints()?;
            let names = store.named_speaker_counts()?;
            let meetings = store.meetings("")?;
            println!(
                "meetings: {}, with names: {}, voice prints in meetings: {}, remembered people: {}",
                meetings.len(),
                names.len(),
                rows.len(),
                known.len()
            );
            for meeting in meetings.iter().rev() {
                let own = rows.iter().filter(|row| row.meeting == meeting.id);
                let named = names
                    .iter()
                    .find(|(id, _)| *id == meeting.id)
                    .map_or(0, |n| n.1);
                println!(
                    "meeting {} state={} named={named} prints={}",
                    meeting.id,
                    meeting.state,
                    own.count()
                );
            }
            for (id, model, _) in &known {
                println!("remembered person #{id}: model {model}");
            }
            // Meetings against each other, directly rather than through what's remembered.
            for (i, first) in rows.iter().enumerate() {
                for second in &rows[i + 1..] {
                    if first.meeting != second.meeting && first.model == second.model {
                        let value: f32 = first
                            .print
                            .iter()
                            .zip(&second.print)
                            .map(|(a, b)| a * b)
                            .sum();
                        println!(
                            "m{} speaker {} vs m{} speaker {}: {value:.2}",
                            first.meeting, first.speaker, second.meeting, second.speaker
                        );
                    }
                }
            }
            for row in &rows {
                let alike: Vec<String> = known
                    .iter()
                    .map(|(id, model, print)| {
                        let same = model == &row.model && print.len() == row.print.len();
                        let value: f32 = print.iter().zip(&row.print).map(|(a, b)| a * b).sum();
                        if same {
                            format!("#{id}={value:.2}")
                        } else {
                            format!("#{id}=other model")
                        }
                    })
                    .collect();
                let speaker = if row.speaker == lokalschrift::meetings::ME {
                    "me"
                } else {
                    row.speaker.as_str()
                };
                println!(
                    "m{} speaker {speaker}: {:.0}s model={} named={} remembered={} suggested={} alike {}",
                    row.meeting,
                    row.seconds,
                    row.model,
                    row.named,
                    row.remembered.is_some(),
                    row.suggested,
                    alike.join(" ")
                );
            }
        }
        Some("speakers") => {
            let threshold = args.get(2).map(|t| t.parse()).transpose()?;
            let count = args.get(3).map(|n| n.parse()).transpose()?;
            speakers(input, threshold, count, &runtime, &models)?;
        }
        Some("meeting") => {
            let count = args.get(2).map(|n| n.parse()).transpose()?;
            meeting(input, count, &runtime, &models, &device, &data)?;
        }
        _ => anyhow::bail!("use: model_check speech|summary|meeting|decode|speakers <file>"),
    }
    Ok(())
}
