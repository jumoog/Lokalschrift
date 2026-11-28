//! Measuring how well speakers are separated and recognized, against recordings whose answer is known.
//! `model_check measure` runs this. See docs/measuring-speakers.md.

use crate::meetings::{
    MERGE_GAP_SECONDS, Turn, UNASSIGNED, Utterance, VoicePrint, merge_turns, suggest_voices,
};
use std::collections::{HashMap, HashSet};

/// Time is compared in steps of this many seconds.
const STEP: f64 = 0.1;

/// Turns from a file of `person start end` lines.
pub fn read_turns(text: &str) -> Vec<Turn> {
    text.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            Some(Turn {
                speaker: parts.next()?.to_string(),
                start: parts.next()?.parse().ok()?,
                end: parts.next()?.parse().ok()?,
            })
        })
        .collect()
}

/// Turns joined as for transcribing, with made-up text of as many words as `words` has in each. Words are
/// `person start end` lines too, so that a known transcript can stand in for the speech model.
pub fn utterances_from_words(turns: &[Turn], words: &[Turn]) -> Vec<Utterance> {
    merge_turns(turns, MERGE_GAP_SECONDS)
        .into_iter()
        .map(|turn| {
            let count = words
                .iter()
                .filter(|word| {
                    let middle = (word.start + word.end) / 2.0;
                    turn.start <= middle && middle <= turn.end
                })
                .count();
            Utterance {
                start: turn.start,
                end: turn.end,
                speaker: turn.speaker,
                text: vec!["x"; count].join(" "),
            }
        })
        .collect()
}

/// Who speaks during each step of the recording.
fn steps(turns: &[Turn]) -> HashMap<u64, Vec<&str>> {
    let mut out: HashMap<u64, Vec<&str>> = HashMap::new();
    for turn in turns {
        for step in (turn.start / STEP) as u64..(turn.end / STEP) as u64 {
            let row = out.entry(step).or_default();
            if !row.contains(&turn.speaker.as_str()) {
                row.push(&turn.speaker);
            }
        }
    }
    out
}

/// How much of the time one person speaks went to the right speaker.
#[derive(Debug, PartialEq)]
pub struct Separation {
    pub people: usize,
    pub speakers: usize,
    /// The share given to the right speaker, with each speaker standing for one person at most.
    pub right: f64,
    /// The share given to nobody.
    pub unassigned: f64,
    /// The share given to someone, but the wrong one.
    pub wrong: f64,
}

/// Each row's best choice of a column, used once at most, by trying them all.
fn best_assignment(values: &[Vec<u64>], column_count: usize) -> u64 {
    fn go(
        values: &[Vec<u64>],
        row: usize,
        used: u32,
        memo: &mut HashMap<(usize, u32), u64>,
    ) -> u64 {
        if row == values.len() {
            return 0;
        }
        if let Some(known) = memo.get(&(row, used)) {
            return *known;
        }
        let mut best = go(values, row + 1, used, memo);
        for (column, value) in values[row].iter().enumerate() {
            if used & (1 << column) == 0 {
                best = best.max(value + go(values, row + 1, used | (1 << column), memo));
            }
        }
        memo.insert((row, used), best);
        best
    }
    debug_assert!(column_count < 32);
    go(values, 0, 0, &mut HashMap::new())
}

/// Compare what was found with the answer. Only steps where exactly one person speaks count.
pub fn compare_turns(truth: &[Turn], found: &[Turn]) -> Separation {
    // What Lokalschrift calls unassigned is given to nobody.
    let found: Vec<Turn> = found
        .iter()
        .filter(|turn| turn.speaker != UNASSIGNED)
        .cloned()
        .collect();
    let found = found.as_slice();
    let true_steps = steps(truth);
    let found_steps = steps(found);
    let mut together: HashMap<(&str, &str), u64> = HashMap::new();
    let (mut alone, mut unassigned) = (0u64, 0u64);
    let mut people: HashSet<&str> = HashSet::new();
    for (step, speaking) in &true_steps {
        let [person] = speaking.as_slice() else {
            continue;
        };
        alone += 1;
        people.insert(person);
        match found_steps.get(step) {
            Some(speakers) => {
                for speaker in speakers {
                    *together.entry((person, speaker)).or_default() += 1;
                }
            }
            None => unassigned += 1,
        }
    }
    let speakers: HashSet<&str> = found.iter().map(|t| t.speaker.as_str()).collect();
    // The speakers who said most: nobody else can be anyone's best choice, and this keeps it quick.
    let mut largest: Vec<&str> = speakers.iter().copied().collect();
    let size = |speaker: &str| -> u64 {
        together
            .iter()
            .filter(|((_, s), _)| *s == speaker)
            .map(|(_, n)| *n)
            .sum()
    };
    largest.sort_by_key(|speaker| (std::cmp::Reverse(size(speaker)), speaker.to_string()));
    largest.truncate(16);
    let people_list: Vec<&str> = people.iter().copied().collect();
    let table: Vec<Vec<u64>> = people_list
        .iter()
        .map(|person| {
            largest
                .iter()
                .map(|speaker| together.get(&(*person, *speaker)).copied().unwrap_or(0))
                .collect()
        })
        .collect();
    let right = best_assignment(&table, largest.len());
    let share = |n: u64| {
        if alone == 0 {
            0.0
        } else {
            n as f64 / alone as f64
        }
    };
    Separation {
        people: people.len(),
        speakers: speakers.len(),
        right: share(right),
        unassigned: share(unassigned),
        wrong: share(alone - right - unassigned),
    }
}

/// Which person each speaker mostly is.
pub fn main_person(truth: &[Turn], found: &[Turn]) -> HashMap<String, String> {
    let true_steps = steps(truth);
    let mut counts: HashMap<&str, HashMap<&str, u64>> = HashMap::new();
    for turn in found.iter().filter(|turn| turn.speaker != UNASSIGNED) {
        for step in (turn.start / STEP) as u64..(turn.end / STEP) as u64 {
            for person in true_steps.get(&step).into_iter().flatten() {
                *counts
                    .entry(&turn.speaker)
                    .or_default()
                    .entry(person)
                    .or_default() += 1;
            }
        }
    }
    counts
        .into_iter()
        .filter_map(|(speaker, row)| {
            let person = row
                .into_iter()
                .max_by_key(|(person, count)| (*count, person.to_string()))?
                .0;
            Some((speaker.to_string(), person.to_string()))
        })
        .collect()
}

/// What suggestions came out, compared with who was really speaking.
#[derive(Debug, Default, PartialEq, Clone, Copy)]
pub struct Suggestions {
    pub right: u32,
    /// Someone remembered got someone else's name.
    pub wrong: u32,
    /// Someone remembered got no name.
    pub missing: u32,
    /// Someone not remembered got a name.
    pub stranger_named: u32,
    /// Someone not remembered got none, as they should.
    pub stranger_quiet: u32,
}

impl Suggestions {
    pub fn add(&mut self, other: Suggestions) {
        self.right += other.right;
        self.wrong += other.wrong;
        self.missing += other.missing;
        self.stranger_named += other.stranger_named;
        self.stranger_quiet += other.stranger_quiet;
    }
}

/// Run Lokalschrift's own suggestion rule over one meeting's speakers.
pub fn count_suggestions(
    voices: &[VoicePrint],
    people: &HashMap<String, String>,
    known: &[(String, Vec<f32>)],
    at_least: f32,
) -> Suggestions {
    let mut names: Vec<&str> = known.iter().map(|(person, _)| person.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    let id = |person: &str| names.iter().position(|n| *n == person).unwrap() as i64;
    let numbered: Vec<(i64, Vec<f32>)> = known
        .iter()
        .map(|(person, print)| (id(person), print.clone()))
        .collect();
    let chosen = suggest_voices(voices, &numbered, at_least);
    let mut counts = Suggestions::default();
    for voice in voices
        .iter()
        .filter(|voice| voice.seconds >= crate::meetings::MIN_SECONDS_TO_RECOGNIZE)
    {
        let Some(person) = people.get(&voice.speaker) else {
            continue;
        };
        let got = chosen.get(&voice.speaker).map(|n| names[*n as usize]);
        match (names.contains(&person.as_str()), got) {
            (true, Some(name)) if name == person => counts.right += 1,
            (true, Some(_)) => counts.wrong += 1,
            (true, None) => counts.missing += 1,
            (false, Some(_)) => counts.stranger_named += 1,
            (false, None) => counts.stranger_quiet += 1,
        }
    }
    counts
}

/// What Lokalschrift keeps of people named in earlier meetings: each meeting's print, and a blend of them in
/// which no meeting hears more than a print does. Speakers too short to remember are left out.
pub fn remembered(
    meetings: &[(Vec<VoicePrint>, HashMap<String, String>)],
) -> Vec<(String, Vec<f32>)> {
    let mut known = Vec::new();
    let mut blends: Vec<(String, Vec<f32>)> = Vec::new();
    for (voices, people) in meetings {
        for voice in voices
            .iter()
            .filter(|voice| voice.seconds >= crate::meetings::MIN_SECONDS_TO_RECOGNIZE)
        {
            let Some(person) = people.get(&voice.speaker) else {
                continue;
            };
            known.push((person.clone(), voice.print.clone()));
            let weight = voice.seconds.min(crate::diarize::VOICE_PRINT_SECONDS) as f32;
            match blends.iter_mut().find(|(name, _)| name == person) {
                Some((_, blend)) => {
                    for (sum, value) in blend.iter_mut().zip(&voice.print) {
                        *sum += value * weight;
                    }
                }
                None => blends.push((
                    person.clone(),
                    voice.print.iter().map(|value| value * weight).collect(),
                )),
            }
        }
    }
    for (person, blend) in blends {
        let length = blend.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-9);
        known.push((person, blend.iter().map(|v| v / length).collect()));
    }
    known
}

/// The hard case for suggestions: someone who isn't remembered, among people who are. Takes each person
/// out in turn. A suggestion for them is then always wrong, and the others should keep theirs.
pub fn leave_each_out(
    meetings: &[(Vec<VoicePrint>, HashMap<String, String>)],
    known: &[(String, Vec<f32>)],
    at_least: f32,
) -> Suggestions {
    let mut names: Vec<&str> = known.iter().map(|(person, _)| person.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    let mut counts = Suggestions::default();
    for name in names {
        let rest: Vec<(String, Vec<f32>)> = known
            .iter()
            .filter(|(person, _)| person != name)
            .cloned()
            .collect();
        for (voices, people) in meetings {
            if people.values().any(|person| person == name) {
                counts.add(count_suggestions(voices, people, &rest, at_least));
            }
        }
    }
    counts
}

/// How well a model's phrase times would split a transcript by speaker, measured against known words.
#[derive(Debug, Default, PartialEq)]
pub struct PhraseScore {
    pub phrases: usize,
    pub words: usize,
    /// Share of the known words that land in a phrase whose main person is theirs. Splitting by phrase
    /// can't do better than this, however well the speakers are separated.
    pub right: f64,
    /// Share of the known words that fall in no phrase.
    pub missed: f64,
    /// Share of phrases with at least two words of someone other than their main person. These are
    /// the ones a transcript would have to show as something to check.
    pub mixed: f64,
    /// Seconds between a phrase's start and the nearest known word start: median and 90th percentile.
    pub start_off: (f64, f64),
    /// The same for a phrase's end and the nearest known word end.
    pub end_off: (f64, f64),
    /// Phrase length in seconds: median and longest.
    pub length: (f64, f64),
}

/// The value below which `share` of `values` lie, or 0 for none.
fn percentile(values: &mut [f64], share: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f64::total_cmp);
    let index = ((values.len() - 1) as f64 * share).round() as usize;
    values[index]
}

/// Scores `phrases` (start and end in seconds) against `words`, each a `person start end` line. A word
/// belongs to the first phrase holding its middle.
pub fn score_phrases(phrases: &[(f64, f64)], words: &[Turn]) -> PhraseScore {
    let mut people: Vec<HashMap<&str, usize>> = vec![HashMap::new(); phrases.len()];
    let mut missed = 0;
    for word in words {
        let middle = (word.start + word.end) / 2.0;
        match phrases
            .iter()
            .position(|&(start, end)| start <= middle && middle <= end)
        {
            Some(index) => *people[index].entry(word.speaker.as_str()).or_default() += 1,
            None => missed += 1,
        }
    }
    let mut right = 0;
    let mut mixed = 0;
    for counts in &people {
        let main = counts.values().copied().max().unwrap_or(0);
        let total: usize = counts.values().sum();
        right += main;
        if total - main >= 2 {
            mixed += 1;
        }
    }
    let nearest = |time: f64, of: fn(&Turn) -> f64| {
        words
            .iter()
            .map(|word| (of(word) - time).abs())
            .fold(f64::INFINITY, f64::min)
    };
    let mut starts: Vec<f64> = phrases
        .iter()
        .map(|&(start, _)| nearest(start, |w| w.start))
        .filter(|off| off.is_finite())
        .collect();
    let mut ends: Vec<f64> = phrases
        .iter()
        .map(|&(_, end)| nearest(end, |w| w.end))
        .filter(|off| off.is_finite())
        .collect();
    let mut lengths: Vec<f64> = phrases.iter().map(|&(start, end)| end - start).collect();
    let share = |count: usize, of: usize| count as f64 / of.max(1) as f64;
    PhraseScore {
        phrases: phrases.len(),
        words: words.len(),
        right: share(right, words.len()),
        missed: share(missed, words.len()),
        mixed: share(mixed, phrases.len()),
        start_off: (percentile(&mut starts, 0.5), percentile(&mut starts, 0.9)),
        end_off: (percentile(&mut ends, 0.5), percentile(&mut ends, 0.9)),
        length: (percentile(&mut lengths, 0.5), percentile(&mut lengths, 1.0)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(speaker: &str, start: f64, end: f64) -> Turn {
        Turn {
            speaker: speaker.to_string(),
            start,
            end,
        }
    }

    fn print(speaker: &str, seconds: f64, values: &[f32]) -> VoicePrint {
        VoicePrint {
            speaker: speaker.to_string(),
            seconds,
            print: values.to_vec(),
        }
    }

    #[test]
    fn lines_of_a_file_become_turns_and_broken_ones_are_left_out() {
        assert_eq!(
            read_turns("Ana 1.5 2\nbroken\nBen 3 4.25\n"),
            vec![turn("Ana", 1.5, 2.0), turn("Ben", 3.0, 4.25)]
        );
    }

    #[test]
    fn known_words_stand_in_for_what_the_speech_model_would_write() {
        let turns = [
            turn("1", 0.0, 1.5),
            turn("1", 2.0, 3.0),
            turn("2", 10.0, 17.0),
        ];
        let words = [
            turn("Ana", 0.25, 0.75),
            turn("Ana", 0.75, 1.25),
            turn("Ana", 2.25, 2.75),
            turn("Ben", 10.0, 10.4),
        ];
        let utterances = utterances_from_words(&turns, &words);
        assert_eq!(utterances.len(), 2, "the first two turns are joined");
        assert_eq!(utterances[0].text, "x x x");
        assert!(crate::meetings::is_real_speech(&utterances[0]));
        assert_eq!(utterances[1].text, "x");
        assert!(!crate::meetings::is_real_speech(&utterances[1]));
    }

    #[test]
    fn a_perfect_separation_is_all_right_whatever_the_speakers_are_called() {
        let truth = [turn("Ana", 0.0, 10.0), turn("Ben", 10.0, 20.0)];
        let found = [turn("1", 0.0, 10.0), turn("2", 10.0, 20.0)];
        let result = compare_turns(&truth, &found);
        assert_eq!((result.people, result.speakers), (2, 2));
        assert!((result.right - 1.0).abs() < 0.01, "{result:?}");
        assert!(result.unassigned < 0.01);
    }

    #[test]
    fn two_people_taken_for_one_only_gets_the_one_right() {
        let truth = [turn("Ana", 0.0, 30.0), turn("Ben", 30.0, 40.0)];
        let result = compare_turns(&truth, &[turn("1", 0.0, 40.0)]);
        assert_eq!(result.speakers, 1);
        assert!((result.right - 0.75).abs() < 0.01, "{result:?}");
    }

    #[test]
    fn one_person_split_in_two_only_counts_one_of_the_parts() {
        let truth = [turn("Ana", 0.0, 40.0)];
        let found = [turn("1", 0.0, 30.0), turn("2", 30.0, 40.0)];
        let result = compare_turns(&truth, &found);
        assert_eq!(result.speakers, 2);
        assert!((result.right - 0.75).abs() < 0.01, "{result:?}");
    }

    #[test]
    fn speech_given_to_nobody_and_people_talking_at_once_are_told_apart() {
        // 10 s of Ana alone that nobody got, then both at once, which doesn't count.
        let truth = [
            turn("Ana", 0.0, 10.0),
            turn("Ana", 10.0, 20.0),
            turn("Ben", 10.0, 20.0),
            turn("Ben", 20.0, 30.0),
        ];
        let found = [turn("1", 10.0, 30.0)];
        let result = compare_turns(&truth, &found);
        assert!((result.unassigned - 0.5).abs() < 0.01, "{result:?}");
        assert!((result.right - 0.5).abs() < 0.01, "{result:?}");
        assert!(result.wrong < 0.01, "{result:?}");
    }

    #[test]
    fn speech_lokalschrift_calls_unassigned_counts_as_given_to_nobody() {
        let truth = [turn("Ana", 0.0, 10.0), turn("Ben", 10.0, 20.0)];
        let found = [
            turn("1", 0.0, 10.0),
            turn(UNASSIGNED, 10.0, 12.0),
            turn("1", 12.0, 20.0),
        ];
        let result = compare_turns(&truth, &found);
        assert_eq!(result.speakers, 1);
        assert!((result.unassigned - 0.1).abs() < 0.01, "{result:?}");
        assert!((result.wrong - 0.4).abs() < 0.01, "{result:?}");
        assert!(!main_person(&truth, &found).contains_key(UNASSIGNED));
    }

    #[test]
    fn a_speaker_counts_as_whoever_they_mostly_are() {
        let truth = [turn("Ana", 0.0, 8.0), turn("Ben", 8.0, 10.0)];
        let people = main_person(&truth, &[turn("1", 0.0, 10.0)]);
        assert_eq!(people["1"], "Ana");
    }

    #[test]
    fn suggestions_are_counted_by_who_really_spoke() {
        let known = vec![
            ("Ana".to_string(), vec![1.0, 0.0, 0.0]),
            ("Ben".to_string(), vec![0.0, 1.0, 0.0]),
        ];
        let people: HashMap<String, String> = [("a", "Ana"), ("b", "Ben"), ("c", "Cem")]
            .map(|(s, p)| (s.to_string(), p.to_string()))
            .into_iter()
            .collect();
        // Ana is recognized, Ben sounds like nobody, and Cem isn't saved.
        let voices = [
            print("a", 60.0, &[1.0, 0.0, 0.0]),
            print("b", 60.0, &[0.0, 0.0, 1.0]),
            print("c", 60.0, &[0.0, 0.0, 1.0]),
        ];
        let counts = count_suggestions(&voices, &people, &known, 0.6);
        assert_eq!(
            counts,
            Suggestions {
                right: 1,
                missing: 1,
                stranger_quiet: 1,
                ..Suggestions::default()
            }
        );
        // Now Cem sounds like Ben, and Ben sounds like Ana while she isn't speaking here.
        let voices = [
            print("b", 60.0, &[1.0, 0.0, 0.0]),
            print("c", 60.0, &[0.0, 1.0, 0.0]),
        ];
        let counts = count_suggestions(&voices, &people, &known, 0.6);
        assert_eq!(
            counts,
            Suggestions {
                wrong: 1,
                stranger_named: 1,
                ..Suggestions::default()
            }
        );
    }

    #[test]
    fn what_is_remembered_is_each_print_and_a_blend_that_no_long_meeting_outweighs() {
        let people: HashMap<String, String> =
            [("a".to_string(), "Ana".to_string())].into_iter().collect();
        let meetings = vec![
            (vec![print("a", 3600.0, &[1.0, 0.0])], people.clone()),
            (vec![print("a", 120.0, &[0.0, 1.0])], people.clone()),
            (vec![print("a", 5.0, &[-1.0, 0.0])], people),
        ];
        let known = remembered(&meetings);
        assert_eq!(
            known.len(),
            3,
            "two prints and the blend: the 5 s one is too short"
        );
        let blend = &known[2].1;
        assert!((blend[0] - blend[1]).abs() < 0.001, "{blend:?}");
    }

    #[test]
    fn taking_someone_out_counts_them_as_a_stranger() {
        let people: HashMap<String, String> = [("a", "Ana"), ("b", "Ben")]
            .map(|(s, p)| (s.to_string(), p.to_string()))
            .into_iter()
            .collect();
        let known = vec![
            ("Ana".to_string(), vec![1.0, 0.0]),
            ("Ben".to_string(), vec![0.0, 1.0]),
        ];
        let meetings = vec![(
            vec![print("a", 60.0, &[1.0, 0.0]), print("b", 60.0, &[0.0, 1.0])],
            people,
        )];
        let counts = leave_each_out(&meetings, &known, 0.6);
        assert_eq!(
            counts,
            Suggestions {
                right: 2,
                stranger_quiet: 2,
                ..Suggestions::default()
            }
        );
    }

    #[test]
    fn a_speaker_with_too_little_speech_is_not_counted() {
        let known = vec![("Ana".to_string(), vec![1.0, 0.0])];
        let people: HashMap<String, String> =
            [("a".to_string(), "Ana".to_string())].into_iter().collect();
        let counts = count_suggestions(&[print("a", 5.0, &[1.0, 0.0])], &people, &known, 0.6);
        assert_eq!(counts, Suggestions::default());
    }

    #[test]
    fn a_phrase_scores_its_words_by_who_said_most_of_them() {
        let words = [
            turn("anna", 0.0, 0.4),
            turn("anna", 0.5, 0.9),
            turn("anna", 1.0, 1.4),
            turn("ben", 1.5, 1.9),
            turn("ben", 2.0, 2.4),
            turn("ben", 5.0, 5.4),
            // In no phrase.
            turn("anna", 9.0, 9.4),
        ];
        let score = score_phrases(&[(0.0, 2.5), (5.1, 5.5)], &words);
        assert_eq!(score.phrases, 2);
        assert_eq!(score.words, 7);
        // Anna's three words in the first phrase, and Ben's one in the second.
        assert!((score.right - 4.0 / 7.0).abs() < 1e-9);
        assert!((score.missed - 1.0 / 7.0).abs() < 1e-9);
        // Only the first holds two words of someone else.
        assert!((score.mixed - 0.5).abs() < 1e-9);
        // The second phrase starts 0.1 s after its word.
        assert!((score.start_off.1 - 0.1).abs() < 1e-9);
        assert!((score.length.1 - 2.5).abs() < 1e-9);
    }

    #[test]
    fn no_phrases_score_as_every_word_missed() {
        let score = score_phrases(&[], &[turn("anna", 0.0, 0.4)]);
        assert!((score.missed - 1.0).abs() < 1e-9);
        assert!(score.right.abs() < 1e-9);
        assert!(score.length.1.abs() < 1e-9);
    }
}
