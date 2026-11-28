//! Meeting logic: combining speaker turns and transcribed text into a transcript.

use crate::difflib;
use std::collections::HashMap;

pub const MIC_FILE: &str = "mic.enc";
pub const SYSTEM_FILE: &str = "system.enc";
pub const ME: &str = "me";
/// Speech that can't be told to be anyone's, such as a lone "ja". Shown as such, it is nobody: never
/// named, never given a voice print and never suggested.
pub const UNASSIGNED: &str = "?";
/// Same-speaker turns closer together than this are transcribed as one.
pub const MERGE_GAP_SECONDS: f64 = 1.0;
pub const MIN_TURN_SECONDS: f64 = 0.3;
/// A track quieter than this (RMS) holds no speech worth analysing.
pub const SILENCE_RMS: f64 = 1e-4;
/// In automatic mode, a "speaker" with less total speech than this is treated as a clustering
/// fragment, such as a lone "ja", and set aside as unassigned.
pub const MIN_SPEAKER_SECONDS: f64 = 2.0;
/// In automatic mode, someone who speaks less than both of these is taken to be noise in the
/// clustering rather than one more person. They join a voice that sounds like theirs, or else are set
/// aside as unassigned. Handing such fragments to the nearest speaker was right a third of the time on
/// AMI's meetings, for about 1.4 % of the speech.
const NEW_SPEAKER_SECONDS: f64 = 30.0;
const NEW_SPEAKER_SHARE: f64 = 0.05;
const ECHO_THRESHOLD: f64 = 0.6;

#[derive(Clone, Debug, PartialEq)]
pub struct Turn {
    pub start: f64,
    pub end: f64,
    pub speaker: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Utterance {
    pub start: f64,
    pub end: f64,
    pub speaker: String,
    pub text: String,
}

/// Join consecutive turns by the same speaker that are less than `gap` seconds apart.
pub fn merge_turns(turns: &[Turn], gap: f64) -> Vec<Turn> {
    let mut sorted = turns.to_vec();
    sorted.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut merged: Vec<Turn> = Vec::new();
    for turn in sorted {
        match merged.last_mut() {
            Some(last) if last.speaker == turn.speaker && turn.start - last.end < gap => {
                last.end = last.end.max(turn.end);
            }
            _ => merged.push(turn),
        }
    }
    merged
}

/// What a speech model wrote for a stretch of audio, with the times it gave, in seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Phrase {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

/// A phrase where someone else speaks at least this long and this share of it is said by two people,
/// so it's left to nobody rather than guessed onto one of them. Below it, someone else's "ja" inside
/// a sentence doesn't take the sentence away from whoever said it.
const MIXED_SECONDS: f64 = 1.0;
const MIXED_SHARE: f64 = 0.2;

/// The stretches of speech in `turns`, whoever speaks: turns `gap` seconds apart or closer are one
/// stretch. Writing these whole gives the speech model whole sentences across a change of speaker.
pub fn speech_spans(turns: &[Turn], gap: f64) -> Vec<(f64, f64)> {
    let mut sorted: Vec<(f64, f64)> = turns.iter().map(|turn| (turn.start, turn.end)).collect();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut spans: Vec<(f64, f64)> = Vec::new();
    for (start, end) in sorted {
        match spans.last_mut() {
            Some(last) if start - last.1 <= gap => last.1 = last.1.max(end),
            _ => spans.push((start, end)),
        }
    }
    spans
}

/// Give each phrase to the speaker whose turns cover most of it. A phrase two people share, by
/// `MIXED_SECONDS` and `MIXED_SHARE`, goes to nobody, as does one no turn comes within `gap` of.
pub fn assign_phrases(phrases: &[Phrase], turns: &[Turn], gap: f64) -> Vec<Utterance> {
    phrases
        .iter()
        .filter(|phrase| !phrase.text.trim().is_empty())
        .map(|phrase| {
            let mut covered: Vec<(&str, f64)> = Vec::new();
            for turn in turns {
                let overlap = phrase.end.min(turn.end) - phrase.start.max(turn.start);
                if overlap <= 0.0 {
                    continue;
                }
                match covered.iter_mut().find(|(who, _)| *who == turn.speaker) {
                    Some((_, seconds)) => *seconds += overlap,
                    None => covered.push((&turn.speaker, overlap)),
                }
            }
            covered.sort_by(|a, b| b.1.total_cmp(&a.1));
            let length = phrase.end - phrase.start;
            let speaker = match covered.as_slice() {
                [] => turns
                    .iter()
                    .map(|turn| {
                        let apart = (turn.start - phrase.end).max(phrase.start - turn.end);
                        (apart, turn.speaker.as_str())
                    })
                    .filter(|(apart, _)| *apart <= gap)
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map_or(UNASSIGNED, |(_, who)| who),
                [(_, _), (_, second), ..]
                    if *second >= MIXED_SECONDS && *second >= MIXED_SHARE * length =>
                {
                    UNASSIGNED
                }
                [(who, _), ..] => *who,
            };
            Utterance {
                start: phrase.start,
                end: phrase.end,
                speaker: speaker.to_string(),
                text: phrase.text.trim().to_string(),
            }
        })
        .collect()
}

/// Set aside the turns of barely-speaking speakers as unassigned, unless nobody says more.
pub fn set_fragments_aside(turns: &[Turn], min_seconds: f64) -> Vec<Turn> {
    let mut totals: HashMap<&str, f64> = HashMap::new();
    for turn in turns {
        *totals.entry(&turn.speaker).or_default() += turn.end - turn.start;
    }
    if totals.values().all(|total| *total < min_seconds) {
        return turns.to_vec();
    }
    turns
        .iter()
        .map(|turn| {
            if totals[turn.speaker.as_str()] >= min_seconds {
                return turn.clone();
            }
            Turn {
                speaker: UNASSIGNED.to_string(),
                ..turn.clone()
            }
        })
        .collect()
}

/// What a speaker sounds like, measured over much of what they said.
pub struct VoicePrint {
    pub speaker: String,
    pub seconds: f64,
    /// Unit length, so that the dot product of two prints is how alike they are.
    pub print: Vec<f32>,
}

pub(crate) fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Which speaker each one really is, by comparing voice prints, longest speakers first.
///
/// Clustering compares a second or two at a time, so on a long recording it splits people into many
/// speakers. How far apart it needs to split depends on the length of the recording, so no one
/// setting suits both short and long ones. A voice print of minutes of speech is far steadier.
pub fn merge_by_voice(prints: &[VoicePrint], same_voice: f32) -> HashMap<String, String> {
    let total: f64 = prints.iter().map(|p| p.seconds).sum();
    let mut ordered: Vec<&VoicePrint> = prints.iter().collect();
    ordered.sort_by(|a, b| b.seconds.total_cmp(&a.seconds));
    let mut people: Vec<(&str, Vec<f32>)> = Vec::new();
    let mut names = HashMap::new();
    for voice in ordered {
        let closest = people
            .iter()
            .enumerate()
            .map(|(index, (_, sum))| {
                let length = dot(sum, sum).sqrt().max(1e-9);
                (index, dot(sum, &voice.print) / length)
            })
            .max_by(|a, b| a.1.total_cmp(&b.1));
        let can_be_new =
            voice.seconds >= NEW_SPEAKER_SECONDS || voice.seconds >= total * NEW_SPEAKER_SHARE;
        match closest {
            // Too little to be someone of their own, and like nobody here.
            Some((_, similarity)) if similarity < same_voice && !can_be_new => {
                names.insert(voice.speaker.clone(), UNASSIGNED.to_string());
            }
            Some((index, similarity)) if similarity >= same_voice => {
                let (name, sum) = &mut people[index];
                names.insert(voice.speaker.clone(), name.to_string());
                for (value, part) in sum.iter_mut().zip(&voice.print) {
                    *value += part * voice.seconds as f32;
                }
            }
            _ => {
                let sum = voice
                    .print
                    .iter()
                    .map(|v| v * voice.seconds as f32)
                    .collect();
                people.push((&voice.speaker, sum));
                names.insert(voice.speaker.clone(), voice.speaker.clone());
            }
        }
    }
    names
}

/// Apply what `merge_by_voice` found. A speaker with no voice print keeps their name.
pub fn rename_speakers(turns: &[Turn], names: &HashMap<String, String>) -> Vec<Turn> {
    turns
        .iter()
        .map(|turn| Turn {
            speaker: names.get(&turn.speaker).unwrap_or(&turn.speaker).clone(),
            ..turn.clone()
        })
        .collect()
}

/// A speaker with less speech than this has too thin a voice print to be suggested as anyone.
pub const MIN_SECONDS_TO_RECOGNIZE: f64 = 10.0;
/// A voice print only hears stretches with at least this many words, at this rate. A lone "ja" whose
/// turn stretches over silence mostly holds the room, or on a call the other side's echo, which on made-up
/// calls gave people other people's voices. Measured on AMI's meetings, this leaves 98 % of the speech.
/// The rate allows for German's long words and the pauses of up to a second inside a turn.
pub const MIN_WORDS_OF_SPEECH: usize = 3;
pub const MIN_WORDS_PER_SECOND: f64 = 1.0;

/// Whether this is real speech rather than a filler, by how many words it holds for its length.
pub fn is_real_speech(utterance: &Utterance) -> bool {
    let words = utterance.text.split_whitespace().count();
    let seconds = utterance.end - utterance.start;
    words >= MIN_WORDS_OF_SPEECH && words as f64 >= MIN_WORDS_PER_SECOND * seconds
}

/// The turns a voice print may hear.
pub fn real_speech(utterances: &[Utterance]) -> Vec<Turn> {
    utterances
        .iter()
        .filter(|utterance| utterance.speaker != UNASSIGNED && is_real_speech(utterance))
        .map(|utterance| Turn {
            start: utterance.start,
            end: utterance.end,
            speaker: utterance.speaker.clone(),
        })
        .collect()
}

/// Everyone who said something but has no voice print, marked as having no real speech, so that naming
/// them can say so rather than blame recognizing having been off.
pub fn mark_without_real_speech(voices: &mut Vec<VoicePrint>, utterances: &[Utterance]) {
    for utterance in utterances.iter().filter(|u| u.speaker != UNASSIGNED) {
        if !voices
            .iter()
            .any(|voice| voice.speaker == utterance.speaker)
        {
            voices.push(VoicePrint {
                speaker: utterance.speaker.clone(),
                seconds: 0.0,
                print: Vec::new(),
            });
        }
    }
}

/// Who each speaker in a meeting might be, by how alike their voice prints are. Each speaker and each
/// known person is used at most once, best match first, since a meeting's speakers are different people.
pub fn suggest_voices(
    voices: &[VoicePrint],
    known: &[(i64, Vec<f32>)],
    at_least: f32,
) -> HashMap<String, i64> {
    let mut pairs: Vec<(f32, &str, i64)> = Vec::new();
    for voice in voices
        .iter()
        .filter(|voice| voice.seconds >= MIN_SECONDS_TO_RECOGNIZE)
    {
        for (person, print) in known {
            if print.len() == voice.print.len() {
                let similarity = dot(print, &voice.print);
                if similarity >= at_least {
                    pairs.push((similarity, &voice.speaker, *person));
                }
            }
        }
    }
    pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut suggestions: HashMap<String, i64> = HashMap::new();
    for (_, speaker, person) in pairs {
        if !suggestions.contains_key(speaker) && !suggestions.values().any(|p| *p == person) {
            suggestions.insert(speaker.to_string(), person);
        }
    }
    suggestions
}

/// A person's voice is the sum of their speakers' prints, each weighted by how long they spoke, which
/// lets a speaker named by mistake be taken out again with a negative weight.
pub fn add_to_voice(sum: &[f32], print: &[f32], seconds: f64) -> Vec<f32> {
    sum.iter()
        .zip(print)
        .map(|(a, b)| a + b * seconds as f32)
        .collect()
}

/// A print scaled to length one, as comparing needs.
pub fn unit_length(print: &[f32]) -> Vec<f32> {
    let length = dot(print, print).sqrt().max(1e-9);
    print.iter().map(|value| value / length).collect()
}

/// The words of a text for picking from, each once, in order. Punctuation isn't part of a word.
pub fn words_of(text: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    for word in text.split(|c: char| !c.is_alphanumeric()) {
        if !word.is_empty() && !words.iter().any(|known| known == word) {
            words.push(word.to_string());
        }
    }
    words
}

/// Rename speakers to `1`, `2`, ... in order of first appearance. Unassigned speech stays so.
pub fn number_speakers(turns: &[Turn]) -> Vec<Turn> {
    let mut sorted = turns.to_vec();
    sorted.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut numbers: HashMap<String, String> = HashMap::new();
    for turn in &mut sorted {
        if turn.speaker == UNASSIGNED {
            continue;
        }
        let next = (numbers.len() + 1).to_string();
        turn.speaker = numbers.entry(turn.speaker.clone()).or_insert(next).clone();
    }
    sorted
}

fn shared_words(text: &str, other: &str) -> f64 {
    let words: Vec<String> = text
        .to_lowercase()
        .split_whitespace()
        .map(str::to_string)
        .collect();
    if words.is_empty() {
        return 0.0;
    }
    let others: Vec<String> = other
        .to_lowercase()
        .split_whitespace()
        .map(str::to_string)
        .collect();
    difflib::matching_size(&words, &others) as f64 / words.len() as f64
}

/// Drop mic utterances that repeat what the speakers were playing at the same time.
pub fn remove_echo(mic: &[Utterance], system: &[Utterance]) -> Vec<Utterance> {
    mic.iter()
        .filter(|utterance| {
            let heard: Vec<&str> = system
                .iter()
                .filter(|other| {
                    other.start < utterance.end + 1.0 && other.end > utterance.start - 1.0
                })
                .map(|other| other.text.as_str())
                .collect();
            heard.is_empty() || shared_words(&utterance.text, &heard.join(" ")) < ECHO_THRESHOLD
        })
        .cloned()
        .collect()
}

/// The name to show for a speaker key.
pub fn speaker_label(speaker: &str, names: &HashMap<String, String>) -> String {
    if let Some(name) = names.get(speaker) {
        return name.clone();
    }
    if speaker == ME {
        "Ich".to_string()
    } else if speaker == UNASSIGNED {
        "Nicht zugeordnet".to_string()
    } else {
        format!("Sprecher {speaker}")
    }
}

/// What a speaker without a name was called before Lokalschrift's text was German, as summaries and tasks
/// written back then still say.
pub fn older_speaker_label(speaker: &str) -> String {
    if speaker == ME {
        "You".to_string()
    } else {
        format!("Speaker {speaker}")
    }
}

pub fn format_time(seconds: f64) -> String {
    let total = seconds as u64;
    let (hours, rest) = (total / 3600, total % 3600);
    let (minutes, secs) = (rest / 60, rest % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{secs:02}")
    } else {
        format!("{minutes:02}:{secs:02}")
    }
}

pub fn format_markdown(
    title: &str,
    date: &str,
    utterances: &[Utterance],
    names: &HashMap<String, String>,
    summary: Option<&str>,
) -> String {
    let mut lines = vec![
        format!("# {title}"),
        String::new(),
        date.to_string(),
        String::new(),
    ];
    if let Some(summary) = summary.filter(|s| !s.is_empty()) {
        lines.extend([
            summary.to_string(),
            String::new(),
            "## Transkript".to_string(),
            String::new(),
        ]);
    }
    for u in utterances {
        lines.push(format!(
            "**{}** ({})  ",
            speaker_label(&u.speaker, names),
            format_time(u.start)
        ));
        lines.push(u.text.clone());
        lines.push(String::new());
    }
    lines.join("\n")
}

/// A file name for a meeting title, without the characters Windows forbids.
pub fn safe_file_name(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '-'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_end_matches(['.', ' ']);
    if cleaned.is_empty() {
        return "Meeting".to_string();
    }
    let stem = cleaned
        .split('.')
        .next()
        .unwrap_or("")
        .trim()
        .to_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c: char| c.is_ascii_digit() && c != '0'));
    if reserved {
        format!("Meeting {cleaned}")
    } else {
        cleaned.to_string()
    }
}

pub fn has_sound(audio: &[f32], sample_rate: usize) -> bool {
    if audio.len() < sample_rate {
        return false;
    }
    let energy: f64 = audio.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (energy / audio.len() as f64).sqrt() > SILENCE_RMS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phrase(start: f64, end: f64, text: &str) -> Phrase {
        Phrase {
            start,
            end,
            text: text.to_string(),
        }
    }

    #[test]
    fn speech_spans_join_turns_close_together_whoever_speaks() {
        let turns = [
            turn(3.0, 5.0, "2"),
            turn(0.0, 2.0, "1"),
            turn(10.0, 12.0, "1"),
        ];
        assert_eq!(speech_spans(&turns, 1.0), [(0.0, 5.0), (10.0, 12.0)]);
    }

    #[test]
    fn a_phrase_goes_to_whoever_says_most_of_it() {
        let turns = [turn(0.0, 4.0, "1"), turn(4.0, 8.0, "2")];
        let said = assign_phrases(
            &[
                phrase(0.2, 3.9, " Guten Morgen. "),
                phrase(4.1, 7.5, "Hallo."),
            ],
            &turns,
            1.0,
        );
        assert_eq!(
            said,
            [
                spoken("1", 0.2, 3.9, "Guten Morgen."),
                spoken("2", 4.1, 7.5, "Hallo.")
            ]
        );
    }

    #[test]
    fn a_phrase_two_people_share_goes_to_nobody_rather_than_a_guess() {
        let turns = [turn(0.0, 3.0, "1"), turn(3.0, 6.0, "2")];
        let said = assign_phrases(&[phrase(1.0, 5.0, "und dann ja genau")], &turns, 1.0);
        assert_eq!(said[0].speaker, UNASSIGNED);
        // Someone else's short "ja" inside a sentence leaves it with whoever said it.
        let turns = [turn(0.0, 6.0, "1"), turn(2.0, 2.5, "2")];
        let said = assign_phrases(&[phrase(0.0, 6.0, "das ist ja so")], &turns, 1.0);
        assert_eq!(said[0].speaker, "1");
    }

    #[test]
    fn a_phrase_outside_every_turn_goes_to_the_nearest_or_to_nobody() {
        let turns = [turn(0.0, 2.0, "1")];
        let said = assign_phrases(
            &[
                phrase(2.3, 3.0, "noch"),
                phrase(9.0, 10.0, "weit weg"),
                phrase(4.0, 5.0, " "),
            ],
            &turns,
            1.0,
        );
        // The empty one is left out.
        assert_eq!(said.len(), 2);
        assert_eq!(said[0].speaker, "1");
        assert_eq!(said[1].speaker, UNASSIGNED);
    }

    fn spoken(speaker: &str, start: f64, end: f64, text: &str) -> Utterance {
        Utterance {
            start,
            end,
            speaker: speaker.to_string(),
            text: text.to_string(),
        }
    }

    #[test]
    fn real_speech_has_enough_words_for_its_length() {
        assert!(is_real_speech(&spoken("1", 0.0, 2.0, "das passt schon so")));
        // Too few words, however short.
        assert!(!is_real_speech(&spoken("1", 0.0, 0.5, "ja genau")));
        // A filler stretched over silence or echo.
        assert!(!is_real_speech(&spoken("1", 0.0, 7.0, "ja das stimmt")));
        // German's long words, at the rate it takes.
        assert!(is_real_speech(&spoken(
            "1",
            0.0,
            4.0,
            "Datenschutzgrundverordnung Betriebsvereinbarung Arbeitnehmervertretung Zustimmung"
        )));
        assert!(!is_real_speech(&spoken("1", 0.0, 3.0, "")));
    }

    #[test]
    fn a_voice_print_hears_only_real_speech() {
        let utterances = [
            spoken("1", 0.0, 2.0, "das passt schon so"),
            spoken("2", 3.0, 9.0, "ja"),
            spoken("1", 10.0, 12.0, "und wie weiter jetzt"),
        ];
        let turns = real_speech(&utterances);
        assert_eq!(turns.len(), 2);
        assert!(turns.iter().all(|turn| turn.speaker == "1"));
    }

    #[test]
    fn someone_with_only_fillers_is_marked_without_a_print_they_could_be_matched_by() {
        let utterances = [
            spoken("1", 0.0, 2.0, "das passt schon so"),
            spoken("2", 3.0, 9.0, "ja"),
            spoken("2", 10.0, 11.0, "ja"),
        ];
        let mut voices = vec![VoicePrint {
            speaker: "1".to_string(),
            seconds: 2.0,
            print: vec![1.0],
        }];
        mark_without_real_speech(&mut voices, &utterances);
        assert_eq!(voices.len(), 2);
        assert_eq!(voices[1].speaker, "2");
        assert_eq!(voices[1].seconds, 0.0);
        assert!(voices[1].print.is_empty());
        // Too thin to be suggested as anyone, or to be suggested to anyone.
        let known = [(7, vec![1.0])];
        let suggested = suggest_voices(&voices, &known, 0.6);
        assert!(!suggested.contains_key("2"));
    }

    #[test]
    fn file_names_avoid_what_windows_forbids() {
        assert_eq!(
            safe_file_name("Meeting 06.11.2026 14:05"),
            "Meeting 06.11.2026 14-05"
        );
        assert_eq!(safe_file_name(r#"a/b\c<d>e"f|g?h*i"#), "a-b-c-d-e-f-g-h-i");
        assert_eq!(safe_file_name("Planung. "), "Planung");
        assert_eq!(safe_file_name(" .. "), "Meeting");
        assert_eq!(safe_file_name("con"), "Meeting con");
        assert_eq!(safe_file_name("COM1.alt"), "Meeting COM1.alt");
        assert_eq!(safe_file_name("Console"), "Console");
    }

    fn long_voice(speaker: &str, print: [f32; 2]) -> VoicePrint {
        voice(speaker, 60.0, print)
    }

    #[test]
    fn a_known_voice_is_suggested_only_when_alike_enough() {
        let known = [(1, vec![1.0, 0.0]), (2, vec![0.0, 1.0])];
        let found = suggest_voices(
            &[long_voice("a", [1.0, 0.1]), long_voice("b", [1.0, 1.0])],
            &known,
            0.8,
        );
        assert_eq!(found.get("a"), Some(&1));
        assert_eq!(found.get("b"), None);
    }

    #[test]
    fn one_person_is_suggested_for_one_speaker_the_closest() {
        let known = [(1, vec![1.0, 0.0])];
        let found = suggest_voices(
            &[long_voice("a", [1.0, 0.3]), long_voice("b", [1.0, 0.1])],
            &known,
            0.8,
        );
        assert_eq!(found.get("b"), Some(&1));
        assert_eq!(found.get("a"), None);
    }

    #[test]
    fn a_little_speech_or_another_models_print_suggests_nobody() {
        let known = [(1, vec![1.0, 0.0])];
        assert!(suggest_voices(&[voice("a", 5.0, [1.0, 0.0])], &known, 0.8).is_empty());
        let longer = [(1, vec![1.0, 0.0, 0.0])];
        assert!(suggest_voices(&[long_voice("a", [1.0, 0.0])], &longer, 0.8).is_empty());
    }

    #[test]
    fn a_voice_leans_on_the_longer_print_and_can_be_taken_out_again() {
        let sum = add_to_voice(&[0.0, 0.0], &[1.0, 0.0], 90.0);
        let both = add_to_voice(&sum, &[0.0, 1.0], 10.0);
        let unit = unit_length(&both);
        assert!(unit[0] > unit[1] * 5.0);
        assert!((dot(&unit, &unit) - 1.0).abs() < 0.001);
        assert_eq!(add_to_voice(&both, &[0.0, 1.0], -10.0), [90.0, 0.0]);
    }

    #[test]
    fn words_are_listed_once_without_punctuation() {
        assert_eq!(
            words_of("Das Angebot, das Angebot: 78.800 Euro!"),
            ["Das", "Angebot", "das", "78", "800", "Euro"]
        );
        assert!(words_of(" ... ").is_empty());
    }

    const SAME_VOICE: f32 = 0.6;

    fn voice(speaker: &str, seconds: f64, print: [f32; 2]) -> VoicePrint {
        let length = (print[0] * print[0] + print[1] * print[1]).sqrt();
        VoicePrint {
            speaker: speaker.to_string(),
            seconds,
            print: vec![print[0] / length, print[1] / length],
        }
    }

    #[test]
    fn parts_of_one_voice_become_one_speaker() {
        let names = merge_by_voice(
            &[
                voice("a", 700.0, [1.0, 0.0]),
                voice("b", 800.0, [0.0, 1.0]),
                voice("c", 200.0, [1.0, 0.2]),
                voice("d", 100.0, [0.2, 1.0]),
            ],
            SAME_VOICE,
        );
        assert_eq!(names["a"], "a");
        assert_eq!(names["b"], "b");
        assert_eq!(names["c"], "a");
        assert_eq!(names["d"], "b");
    }

    #[test]
    fn a_different_voice_stays_a_speaker_of_its_own() {
        let names = merge_by_voice(
            &[voice("a", 20.0, [1.0, 0.0]), voice("b", 6.0, [0.0, 1.0])],
            SAME_VOICE,
        );
        assert_eq!(names["b"], "b");
    }

    #[test]
    fn a_little_speech_in_a_long_recording_joins_the_closest_voice() {
        let names = merge_by_voice(
            &[
                voice("a", 800.0, [1.0, 0.0]),
                voice("b", 800.0, [0.0, 1.0]),
                voice("c", 12.0, [1.0, 0.8]),
                voice("d", 40.0, [-1.0, 0.0]),
            ],
            SAME_VOICE,
        );
        assert_eq!(names["c"], "a");
        assert_eq!(names["d"], "d");
    }

    #[test]
    fn merged_names_reach_the_turns() {
        let names = HashMap::from([("c".to_string(), "a".to_string())]);
        let turns = [
            turn(0.0, 1.0, "c"),
            turn(1.0, 2.0, "a"),
            turn(2.0, 3.0, "z"),
        ];
        assert_eq!(
            rename_speakers(&turns, &names),
            [
                turn(0.0, 1.0, "a"),
                turn(1.0, 2.0, "a"),
                turn(2.0, 3.0, "z")
            ]
        );
    }

    #[test]
    fn nobody_is_left_without_a_name() {
        assert!(merge_by_voice(&[], SAME_VOICE).is_empty());
        let names = merge_by_voice(&[voice("a", 1.0, [1.0, 0.0])], SAME_VOICE);
        assert_eq!(names["a"], "a");
    }

    fn turn(start: f64, end: f64, speaker: &str) -> Turn {
        Turn {
            start,
            end,
            speaker: speaker.to_string(),
        }
    }

    fn said(start: f64, end: f64, speaker: &str, text: &str) -> Utterance {
        Utterance {
            start,
            end,
            speaker: speaker.to_string(),
            text: text.to_string(),
        }
    }

    #[test]
    fn merge_joins_only_same_speaker_close_together() {
        let turns = [
            turn(5.0, 6.0, "a"),
            turn(0.0, 1.0, "a"),
            turn(1.5, 2.0, "a"),
            turn(2.2, 3.0, "b"),
            turn(4.5, 4.9, "a"),
        ];
        assert_eq!(
            merge_turns(&turns, 1.0),
            vec![
                turn(0.0, 2.0, "a"),
                turn(2.2, 3.0, "b"),
                turn(4.5, 6.0, "a")
            ]
        );
    }

    #[test]
    fn numbering_uses_first_appearance() {
        let result = number_speakers(&[
            turn(2.0, 3.0, "0"),
            turn(0.0, 1.0, "7"),
            turn(4.0, 5.0, "7"),
        ]);
        let speakers: Vec<&str> = result.iter().map(|t| t.speaker.as_str()).collect();
        assert_eq!(speakers, ["1", "2", "1"]);
    }

    #[test]
    fn a_barely_speaking_speaker_is_set_aside_unless_nobody_says_more() {
        let turns = [
            Turn {
                start: 0.0,
                end: 5.0,
                speaker: "a".into(),
            },
            Turn {
                start: 5.0,
                end: 5.5,
                speaker: "b".into(),
            },
            Turn {
                start: 6.0,
                end: 9.0,
                speaker: "c".into(),
            },
        ];
        let speakers: Vec<String> = set_fragments_aside(&turns, 2.0)
            .into_iter()
            .map(|turn| turn.speaker)
            .collect();
        assert_eq!(speakers, ["a", UNASSIGNED, "c"]);
        let short = &turns[1..2];
        assert_eq!(set_fragments_aside(short, 2.0), short.to_vec());
    }

    #[test]
    fn a_short_voice_like_nobody_is_set_aside_and_one_like_someone_joins_them() {
        let print = |speaker: &str, seconds: f64, print: &[f32]| VoicePrint {
            speaker: speaker.to_string(),
            seconds,
            print: print.to_vec(),
        };
        let prints = [
            print("1", 600.0, &[1.0, 0.0]),
            print("2", 400.0, &[0.0, 1.0]),
            print("3", 10.0, &[0.95, 0.31]),
            print("4", 10.0, &[-0.7, -0.7]),
        ];
        let names = merge_by_voice(&prints, 0.6);
        assert_eq!(names["3"], "1");
        assert_eq!(names["4"], UNASSIGNED);
        assert_eq!(names["2"], "2");
    }

    #[test]
    fn unassigned_speech_is_not_numbered_and_is_called_so() {
        let turns = [
            Turn {
                start: 0.0,
                end: 1.0,
                speaker: UNASSIGNED.into(),
            },
            Turn {
                start: 1.0,
                end: 2.0,
                speaker: "x".into(),
            },
        ];
        let numbered = number_speakers(&turns);
        assert_eq!(numbered[0].speaker, UNASSIGNED);
        assert_eq!(numbered[1].speaker, "1");
        assert_eq!(
            speaker_label(UNASSIGNED, &HashMap::new()),
            "Nicht zugeordnet"
        );
    }

    #[test]
    fn unassigned_speech_gets_no_voice_print() {
        let utterances = [Utterance {
            start: 0.0,
            end: 2.0,
            speaker: UNASSIGNED.into(),
            text: "das ist so nicht ganz".into(),
        }];
        assert!(real_speech(&utterances).is_empty());
        let mut voices = Vec::new();
        mark_without_real_speech(&mut voices, &utterances);
        assert!(voices.is_empty());
    }

    #[test]
    fn echo_is_dropped_but_real_speech_stays() {
        let system = [said(
            10.0,
            14.0,
            "1",
            "Wir sollten das Angebot bis Freitag fertig haben.",
        )];
        let echo = said(10.2, 14.0, ME, "wir sollten das Angebot bis Freitag fertig");
        let later = said(
            20.0,
            22.0,
            ME,
            "Wir sollten das Angebot bis Freitag fertig haben.",
        );
        let talking = said(11.0, 13.0, ME, "Ja, das klingt für mich gut.");
        assert_eq!(
            remove_echo(&[echo, later.clone(), talking.clone()], &system),
            vec![later, talking]
        );
    }

    #[test]
    fn labels_and_markdown() {
        let names = HashMap::from([("2".to_string(), "Anna".to_string())]);
        assert_eq!(speaker_label(ME, &HashMap::new()), "Ich");
        assert_eq!(speaker_label("2", &HashMap::new()), "Sprecher 2");
        assert_eq!(speaker_label("2", &names), "Anna");
        assert_eq!(format_time(65.0), "01:05");
        assert_eq!(format_time(3725.0), "1:02:05");
        let text = format_markdown(
            "Jour fixe",
            "06.11.2026",
            &[said(65.0, 70.0, "2", "Hallo")],
            &names,
            None,
        );
        assert!(
            text.contains("# Jour fixe")
                && text.contains("**Anna** (01:05)")
                && text.contains("Hallo")
        );
        assert!(!text.contains("Transkript"));
    }

    #[test]
    fn export_puts_the_summary_first() {
        let text = format_markdown(
            "A",
            "1.1.",
            &[said(0.0, 1.0, "1", "Hallo")],
            &HashMap::new(),
            Some("## Zusammenfassung\nKurz"),
        );
        assert!(text.find("## Zusammenfassung").unwrap() < text.find("Hallo").unwrap());
    }

    #[test]
    fn silence_has_no_sound() {
        assert!(!has_sound(&[0.0; 16_000], 16_000));
        assert!(!has_sound(&[0.5; 100], 16_000));
        assert!(has_sound(&[0.5; 16_000], 16_000));
    }
}
