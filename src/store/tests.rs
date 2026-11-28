use super::task_list::OLD_SUMMARIES_READ_SETTING;
use super::voices::print_to_bytes;
use super::*;
use crate::secure::DATABASE_FILE;
use crate::test_support::temp_dir;

const KEY: [u8; 32] = [3; 32];
const OTHER: [u8; 32] = [4; 32];
const SECRET: &str = "Vertrauliches Angebot";

fn voice(speaker: &str, print: [f32; 2]) -> VoicePrint {
    VoicePrint {
        speaker: speaker.to_string(),
        seconds: 60.0,
        print: print.to_vec(),
    }
}

#[test]
fn a_speaker_with_only_fillers_is_neither_remembered_nor_suggested_and_is_explained() {
    let mut store = Store::open(&temp_dir().join(DATABASE_FILE), &KEY).unwrap();
    let id = store
        .create_meeting("Erfunden", "done", None, None)
        .unwrap();
    let other = store.create_meeting("Anderes", "done", None, None).unwrap();
    store
        .set_meeting_voices(
            other,
            "m",
            &[VoicePrint {
                speaker: "1".to_string(),
                seconds: 60.0,
                print: vec![1.0, 0.0],
            }],
        )
        .unwrap();
    store.remember_voice(other, "1", "Mira").unwrap();
    store
        .set_meeting_voices(
            id,
            "m",
            &[VoicePrint {
                speaker: "1".to_string(),
                seconds: 0.0,
                print: Vec::new(),
            }],
        )
        .unwrap();
    store
        .finish_meeting(
            id,
            &[Utterance {
                start: 0.0,
                end: 5.0,
                speaker: "1".to_string(),
                text: "ja".to_string(),
            }],
        )
        .unwrap();

    assert!(store.voice_suggestions(id).unwrap().is_empty());
    assert_eq!(
        store.why_no_suggestion(id, true).unwrap(),
        Some(NoSuggestion::TooLittleSpeech)
    );
    assert_eq!(
        store.remember_voice(id, "1", "Ben").unwrap(),
        Remembered::TooLittleSpeech { seconds: 0.0 }
    );
    let names: Vec<String> = store
        .known_voices()
        .unwrap()
        .into_iter()
        .map(|voice| voice.name)
        .collect();
    assert_eq!(names, ["Mira"]);
}

#[test]
fn a_named_voice_is_suggested_in_a_later_meeting() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let first = store.create_meeting("a", "queued", None, None).unwrap();
    store
        .set_meeting_voices(
            first,
            "m",
            &[voice("1", [1.0, 0.0]), voice("2", [0.0, 1.0])],
        )
        .unwrap();
    assert!(store.voice_suggestions(first).unwrap().is_empty());
    store.remember_voice(first, "1", "Anna").unwrap();
    assert_eq!(store.known_voices().unwrap()[0].name, "Anna");

    let second = store.create_meeting("b", "queued", None, None).unwrap();
    store
        .set_meeting_voices(
            second,
            "m",
            &[voice("1", [0.0, 1.0]), voice("2", [1.0, 0.0])],
        )
        .unwrap();
    assert_eq!(
        store.voice_suggestions(second).unwrap(),
        [VoiceSuggestion {
            speaker: "2".to_string(),
            name: "Anna".to_string()
        }]
    );

    // Naming them, or saying it isn't them, ends the suggestion.
    store.set_speaker_name(second, "2", "Anna").unwrap();
    assert!(store.voice_suggestions(second).unwrap().is_empty());
}

#[test]
fn a_name_already_used_in_a_meeting_isnt_suggested_again() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let first = store.create_meeting("a", "queued", None, None).unwrap();
    store
        .set_meeting_voices(first, "m", &[voice("1", [1.0, 0.0])])
        .unwrap();
    store.remember_voice(first, "1", "Anna").unwrap();
    let second = store.create_meeting("b", "queued", None, None).unwrap();
    store
        .set_meeting_voices(second, "m", &[voice("1", [1.0, 0.0])])
        .unwrap();
    store.set_speaker_name(second, "2", "anna").unwrap();
    assert!(store.voice_suggestions(second).unwrap().is_empty());
}

#[test]
fn correcting_a_name_moves_the_voice_to_the_right_person() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let meeting = |store: &mut Store, print| {
        let id = store.create_meeting("a", "queued", None, None).unwrap();
        store
            .set_meeting_voices(id, "m", &[voice("1", print)])
            .unwrap();
        id
    };
    let anna = meeting(&mut store, [1.0, 0.0]);
    store.remember_voice(anna, "1", "Anna").unwrap();
    let berta = meeting(&mut store, [0.0, 1.0]);
    store.remember_voice(berta, "1", "Anna").unwrap();
    store.remember_voice(berta, "1", "Berta").unwrap();

    // Anna sounds like herself again, and Berta is someone of her own.
    let known = store.known_voices().unwrap();
    assert_eq!(known.len(), 2);
    assert!(known.iter().all(|person| person.seconds == 60.0));
    let later = meeting(&mut store, [1.0, 0.0]);
    assert_eq!(store.voice_suggestions(later).unwrap()[0].name, "Anna");
    let later = meeting(&mut store, [0.0, 1.0]);
    assert_eq!(store.voice_suggestions(later).unwrap()[0].name, "Berta");

    // Someone who only existed through a mistake is gone once it's corrected.
    store.remember_voice(berta, "1", "Clara").unwrap();
    let names: Vec<String> = store
        .known_voices()
        .unwrap()
        .into_iter()
        .map(|person| person.name)
        .collect();
    assert_eq!(names, ["Anna", "Clara"]);
}

#[test]
fn naming_a_speaker_twice_counts_their_speech_once_whatever_the_case() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let id = store.create_meeting("a", "queued", None, None).unwrap();
    store
        .set_meeting_voices(id, "m", &[voice("1", [1.0, 0.0])])
        .unwrap();
    store.remember_voice(id, "1", "Anna").unwrap();
    store.remember_voice(id, "1", "anna").unwrap();
    let known = store.known_voices().unwrap();
    assert_eq!(known.len(), 1);
    assert_eq!(known[0].seconds, 60.0);
}

#[test]
fn naming_a_speaker_says_what_became_of_their_voice() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let id = store.create_meeting("Runde", "done", None, None).unwrap();
    let brief = VoicePrint {
        speaker: "2".to_string(),
        seconds: 3.0,
        print: vec![0.0, 1.0],
    };
    store
        .set_meeting_voices(id, "m", &[voice("1", [1.0, 0.0]), brief])
        .unwrap();
    for (speaker, name) in [("1", "Anna"), ("2", "Berta"), ("3", "Clara")] {
        store.set_speaker_name(id, speaker, name).unwrap();
    }
    assert_eq!(
        store.remember_voice(id, "1", "Anna").unwrap(),
        Remembered::Saved
    );
    assert_eq!(
        store.remember_voice(id, "2", "Berta").unwrap(),
        Remembered::TooLittleSpeech { seconds: 3.0 }
    );
    assert_eq!(
        store.remember_voice(id, "3", "Clara").unwrap(),
        Remembered::NoPrint
    );
    assert_eq!(
        store.remember_voice(id, "1", "Anna").unwrap(),
        Remembered::Saved
    );

    // The names it couldn't remember stay listed, with what's known about why.
    let without = store.names_without_voice().unwrap();
    assert_eq!(
        without,
        [
            NameWithoutVoice {
                name: "Berta".to_string(),
                meeting: "Runde".to_string(),
                seconds: Some(3.0)
            },
            NameWithoutVoice {
                name: "Clara".to_string(),
                meeting: "Runde".to_string(),
                seconds: None
            },
        ]
    );
}

#[test]
fn a_name_remembered_elsewhere_isnt_listed_as_missing_and_nor_is_one_forgotten() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let old = store.create_meeting("Alt", "done", None, None).unwrap();
    store.set_speaker_name(old, "1", "Anna").unwrap();
    assert_eq!(store.names_without_voice().unwrap().len(), 1);

    let new = store.create_meeting("Neu", "done", None, None).unwrap();
    store
        .set_meeting_voices(new, "m", &[voice("1", [1.0, 0.0])])
        .unwrap();
    store.set_speaker_name(new, "1", "anna").unwrap();
    store.remember_voice(new, "1", "anna").unwrap();
    assert!(store.names_without_voice().unwrap().is_empty());

    // Forgetting is a choice, not something to warn about.
    let person = store.known_voices().unwrap()[0].id;
    store.delete_known_voice(person).unwrap();
    assert!(store.names_without_voice().unwrap().is_empty());

    // And remembering the name again undoes that.
    store
        .set_meeting_voices(new, "m", &[voice("1", [1.0, 0.0])])
        .unwrap();
    store.remember_voice(new, "1", "Anna").unwrap();
    let person = store.known_voices().unwrap()[0].id;
    store
        .db
        .execute("DELETE FROM known_voices WHERE id = ?1", [person])
        .unwrap();
    assert_eq!(store.names_without_voice().unwrap().len(), 2);
}

/// A finished meeting with someone speaking who has no name yet.
fn meeting_with_a_speaker(store: &mut Store, title: &str) -> i64 {
    let id = store.create_meeting(title, "queued", None, None).unwrap();
    store
        .finish_meeting(
            id,
            &[Utterance {
                start: 0.0,
                end: 1.0,
                speaker: "1".to_string(),
                text: "Hallo".to_string(),
            }],
        )
        .unwrap();
    id
}

fn remembered_anna(store: &mut Store, model: &str) {
    let id = store.create_meeting("Anna", "done", None, None).unwrap();
    store
        .set_meeting_voices(id, model, &[voice("1", [1.0, 0.0])])
        .unwrap();
    store.remember_voice(id, "1", "Anna").unwrap();
}

#[test]
fn a_meeting_says_why_nobody_is_suggested() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let id = meeting_with_a_speaker(&mut store, "a");

    // Nobody to suggest, so nothing to explain.
    assert_eq!(store.why_no_suggestion(id, true).unwrap(), None);

    remembered_anna(&mut store, "m");
    assert_eq!(
        store.why_no_suggestion(id, false).unwrap(),
        Some(NoSuggestion::RecognizingOff)
    );
    assert_eq!(
        store.why_no_suggestion(id, true).unwrap(),
        Some(NoSuggestion::NoPrints)
    );

    store
        .set_meeting_voices(id, "other", &[voice("1", [1.0, 0.0])])
        .unwrap();
    assert_eq!(
        store.why_no_suggestion(id, true).unwrap(),
        Some(NoSuggestion::OtherModel)
    );

    let brief = VoicePrint {
        speaker: "1".to_string(),
        seconds: 3.0,
        print: vec![1.0, 0.0],
    };
    store.set_meeting_voices(id, "m", &[brief]).unwrap();
    assert_eq!(
        store.why_no_suggestion(id, true).unwrap(),
        Some(NoSuggestion::TooLittleSpeech)
    );

    store
        .set_meeting_voices(id, "m", &[voice("1", [0.5, 0.866])])
        .unwrap();
    let Some(NoSuggestion::NotAlike {
        name,
        alike,
        needed,
    }) = store.why_no_suggestion(id, true).unwrap()
    else {
        panic!("expected to hear who came closest");
    };
    assert_eq!(name, "Anna");
    assert!((alike - 0.5).abs() < 0.01, "{alike}");
    assert_eq!(needed, speaker_model("m").recognize_voice);
}

#[test]
fn a_meeting_with_a_suggestion_or_nobody_left_to_name_has_nothing_to_explain() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    remembered_anna(&mut store, "m");
    let id = meeting_with_a_speaker(&mut store, "a");
    store
        .set_meeting_voices(id, "m", &[voice("1", [1.0, 0.0])])
        .unwrap();
    assert_eq!(store.voice_suggestions(id).unwrap().len(), 1);
    assert_eq!(store.why_no_suggestion(id, true).unwrap(), None);

    // Turned down, it's the user's own answer, and needs no explaining.
    store.dismiss_voice_suggestion(id, "1").unwrap();
    assert_eq!(store.why_no_suggestion(id, true).unwrap(), None);

    // Everyone in it named.
    store
        .set_meeting_voices(id, "m", &[voice("1", [1.0, 0.0])])
        .unwrap();
    store.set_speaker_name(id, "1", "Berta").unwrap();
    assert_eq!(store.why_no_suggestion(id, false).unwrap(), None);

    // Still being processed.
    let waiting = store.create_meeting("b", "queued", None, None).unwrap();
    assert_eq!(store.why_no_suggestion(waiting, true).unwrap(), None);
}

#[test]
fn a_forgotten_name_is_only_kept_while_a_meeting_has_it() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let id = store.create_meeting("a", "done", None, None).unwrap();
    store
        .set_meeting_voices(id, "m", &[voice("1", [1.0, 0.0])])
        .unwrap();
    store.set_speaker_name(id, "1", "Anna").unwrap();
    store.remember_voice(id, "1", "Anna").unwrap();
    let person = store.known_voices().unwrap()[0].id;
    store.delete_known_voice(person).unwrap();
    let count = |store: &Store| -> i64 {
        store
            .db
            .query_row("SELECT count(*) FROM forgotten_names", [], |row| row.get(0))
            .unwrap()
    };
    assert_eq!(count(&store), 1);
    store.delete_meeting(id).unwrap();
    assert_eq!(count(&store), 0);
}

#[test]
fn a_speaker_with_little_speech_isnt_remembered() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let id = store.create_meeting("a", "queued", None, None).unwrap();
    let brief = VoicePrint {
        speaker: "1".to_string(),
        seconds: 3.0,
        print: vec![1.0, 0.0],
    };
    store.set_meeting_voices(id, "m", &[brief]).unwrap();
    store.remember_voice(id, "1", "Anna").unwrap();
    assert!(store.known_voices().unwrap().is_empty());
}

#[test]
fn forgetting_someone_drops_their_prints_from_meetings_too() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let named = store.create_meeting("a", "queued", None, None).unwrap();
    store
        .set_meeting_voices(named, "m", &[voice("1", [1.0, 0.0])])
        .unwrap();
    store.remember_voice(named, "1", "Anna").unwrap();
    let suggested = store.create_meeting("b", "queued", None, None).unwrap();
    store
        .set_meeting_voices(
            suggested,
            "m",
            &[voice("1", [1.0, 0.0]), voice("2", [0.0, 1.0])],
        )
        .unwrap();
    let person = store.known_voices().unwrap()[0].id;
    store.delete_known_voice(person).unwrap();
    let left: Vec<String> = store
        .db
        .prepare("SELECT speaker FROM meeting_voices")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(|speaker| speaker.unwrap())
        .collect();
    // Only the other person in the second meeting is left.
    assert_eq!(left, ["2"]);
}

#[test]
fn deleted_data_is_overwritten() {
    let dir = temp_dir();
    let store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let on: i64 = store
        .db
        .query_row("PRAGMA secure_delete", [], |row| row.get(0))
        .unwrap();
    assert_eq!(on, 1);
}

/// Three prints with the likenesses measured between real meetings on TitaNet: a long meeting on
/// another line, then two short ones on the same microphone.
const LONG_MEETING: [f32; 3] = [1.0, 0.0, 0.0];
const FIRST_SHORT: [f32; 3] = [0.74, 0.6726, 0.0];
const SECOND_SHORT: [f32; 3] = [0.68, 0.6346, 0.3673];

fn long_voice(speaker: &str, seconds: f64, print: [f32; 3]) -> VoicePrint {
    VoicePrint {
        speaker: speaker.to_string(),
        seconds,
        print: print.to_vec(),
    }
}

#[test]
fn the_same_voice_is_suggested_after_a_long_meeting_elsewhere() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    for (print, seconds) in [(LONG_MEETING, 1061.0), (FIRST_SHORT, 38.0)] {
        let id = store.create_meeting("a", "done", None, None).unwrap();
        store
            .set_meeting_voices(id, "titanet", &[long_voice("1", seconds, print)])
            .unwrap();
        store.set_speaker_name(id, "1", "Kilian").unwrap();
        store.remember_voice(id, "1", "Kilian").unwrap();
    }
    let later = store.create_meeting("b", "done", None, None).unwrap();
    store
        .set_meeting_voices(later, "titanet", &[long_voice("1", 29.0, SECOND_SHORT)])
        .unwrap();
    assert_eq!(
        store.voice_suggestions(later).unwrap(),
        [VoiceSuggestion {
            speaker: "1".to_string(),
            name: "Kilian".to_string()
        }]
    );
}

#[test]
fn a_voice_is_found_through_the_one_meeting_it_sounds_like() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let voice = |seconds: f64, print: [f32; 3]| [long_voice("1", seconds, print)];
    for (print, seconds) in [([1.0, 0.0, 0.0], 600.0), ([0.0, 1.0, 0.0], 12.0)] {
        let id = store.create_meeting("a", "done", None, None).unwrap();
        store
            .set_meeting_voices(id, "m", &voice(seconds, print))
            .unwrap();
        store.remember_voice(id, "1", "Anna").unwrap();
    }
    let later = store.create_meeting("b", "done", None, None).unwrap();
    store
        .set_meeting_voices(later, "m", &voice(30.0, [0.0, 1.0, 0.0]))
        .unwrap();
    assert_eq!(store.voice_suggestions(later).unwrap()[0].name, "Anna");
}

#[test]
fn naming_someone_after_a_later_meeting_was_processed_still_suggests_them() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let first = store.create_meeting("a", "done", None, None).unwrap();
    store
        .set_meeting_voices(first, "m", &[voice("1", [1.0, 0.0])])
        .unwrap();
    let second = store.create_meeting("b", "done", None, None).unwrap();
    store
        .set_meeting_voices(second, "m", &[voice("1", [1.0, 0.0])])
        .unwrap();
    assert!(store.voice_suggestions(second).unwrap().is_empty());
    store.set_speaker_name(first, "1", "Anna").unwrap();
    store.remember_voice(first, "1", "Anna").unwrap();
    assert_eq!(store.voice_suggestions(second).unwrap()[0].name, "Anna");
}

#[test]
fn what_was_turned_down_stays_turned_down_when_someone_else_gets_named() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let first = store.create_meeting("a", "done", None, None).unwrap();
    store
        .set_meeting_voices(
            first,
            "m",
            &[voice("1", [1.0, 0.0]), voice("2", [0.0, 1.0])],
        )
        .unwrap();
    store.remember_voice(first, "1", "Anna").unwrap();
    let second = store.create_meeting("b", "done", None, None).unwrap();
    store
        .set_meeting_voices(second, "m", &[voice("1", [1.0, 0.0])])
        .unwrap();
    store.dismiss_voice_suggestion(second, "1").unwrap();
    store.remember_voice(first, "2", "Berta").unwrap();
    assert!(store.voice_suggestions(second).unwrap().is_empty());
}

#[test]
fn a_meeting_doesnt_suggest_its_own_speakers_to_each_other() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let id = store.create_meeting("a", "done", None, None).unwrap();
    store
        .set_meeting_voices(id, "m", &[voice("1", [1.0, 0.0]), voice("2", [1.0, 0.1])])
        .unwrap();
    store.remember_voice(id, "1", "Anna").unwrap();
    assert!(store.voice_suggestions(id).unwrap().is_empty());
}

#[test]
fn deleting_the_meeting_a_suggestion_rests_on_takes_the_suggestion_away() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let voice = |print: [f32; 3]| [long_voice("1", 30.0, print)];
    let long = store.create_meeting("a", "done", None, None).unwrap();
    store
        .set_meeting_voices(long, "m", &[long_voice("1", 600.0, [1.0, 0.0, 0.0])])
        .unwrap();
    store.remember_voice(long, "1", "Anna").unwrap();
    let short = store.create_meeting("b", "done", None, None).unwrap();
    store
        .set_meeting_voices(short, "m", &voice([0.0, 1.0, 0.0]))
        .unwrap();
    store.remember_voice(short, "1", "Anna").unwrap();
    let later = store.create_meeting("c", "done", None, None).unwrap();
    store
        .set_meeting_voices(later, "m", &voice([0.0, 1.0, 0.0]))
        .unwrap();
    assert_eq!(store.voice_suggestions(later).unwrap().len(), 1);
    store.delete_meeting(short).unwrap();
    assert!(store.voice_suggestions(later).unwrap().is_empty());
}

#[test]
fn one_print_counts_for_at_most_as_much_speech_as_it_hears() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    for (print, seconds) in [([1.0, 0.0, 0.0], 6000.0), ([0.0, 1.0, 0.0], 30.0)] {
        let id = store.create_meeting("a", "done", None, None).unwrap();
        store
            .set_meeting_voices(id, "m", &[long_voice("1", seconds, print)])
            .unwrap();
        store.remember_voice(id, "1", "Anna").unwrap();
    }
    let (_, _, voice) = store.known_prints().unwrap().remove(0);
    // 120 seconds against 30, and not 6000 against 30.
    assert!((voice[0] / voice[1] - 4.0).abs() < 0.01, "{voice:?}");
    // What's shown is how long they really spoke.
    assert_eq!(store.known_voices().unwrap()[0].seconds, 6030.0);
}

#[test]
fn you_are_recognized_from_a_call_in_another_call_and_alone() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let first = store.create_meeting("a", "done", None, None).unwrap();
    store
        .set_meeting_voices(
            first,
            "m",
            &[
                voice("1", [0.0, 1.0]),
                voice(crate::meetings::ME, [1.0, 0.0]),
            ],
        )
        .unwrap();
    store
        .set_speaker_name(first, crate::meetings::ME, "Kilian")
        .unwrap();
    store
        .remember_voice(first, crate::meetings::ME, "Kilian")
        .unwrap();
    assert_eq!(store.known_voices().unwrap()[0].name, "Kilian");

    let call = store.create_meeting("b", "done", None, None).unwrap();
    store
        .set_meeting_voices(call, "m", &[voice(crate::meetings::ME, [1.0, 0.0])])
        .unwrap();
    assert_eq!(
        store.voice_suggestions(call).unwrap(),
        [VoiceSuggestion {
            speaker: crate::meetings::ME.to_string(),
            name: "Kilian".to_string()
        }]
    );

    let alone = store.create_meeting("c", "done", None, None).unwrap();
    store
        .set_meeting_voices(alone, "m", &[voice("1", [1.0, 0.0])])
        .unwrap();
    assert_eq!(store.voice_suggestions(alone).unwrap()[0].name, "Kilian");

    // And it goes when you forget it, like anyone else's.
    let person = store.known_voices().unwrap()[0].id;
    store.delete_known_voice(person).unwrap();
    assert!(store.known_voices().unwrap().is_empty());
    assert!(store.voice_suggestions(call).unwrap().is_empty());
}

#[test]
fn opening_works_out_suggestions_again() {
    let dir = temp_dir();
    let path = dir.join(DATABASE_FILE);
    {
        let mut store = Store::open(&path, &KEY).unwrap();
        let first = store.create_meeting("a", "done", None, None).unwrap();
        store
            .set_meeting_voices(first, "m", &[voice("1", [1.0, 0.0])])
            .unwrap();
        store.remember_voice(first, "1", "Anna").unwrap();
        let second = store.create_meeting("b", "done", None, None).unwrap();
        store
            .set_meeting_voices(second, "m", &[voice("1", [1.0, 0.0])])
            .unwrap();
        // As an older version left it, with a stricter idea of what's alike.
        store
            .db
            .execute("UPDATE meeting_voices SET suggestion = NULL", [])
            .unwrap();
    }
    let store = Store::open(&path, &KEY).unwrap();
    let later = store.meetings("").unwrap()[0].id;
    assert_eq!(store.voice_suggestions(later).unwrap()[0].name, "Anna");
}

#[test]
fn a_database_from_before_turning_down_is_brought_up_to_date() {
    let dir = temp_dir();
    let path = dir.join(DATABASE_FILE);
    {
        let store = Store::open(&path, &KEY).unwrap();
        store
            .db
            .execute_batch("ALTER TABLE meeting_voices DROP COLUMN dismissed")
            .unwrap();
    }
    let mut store = Store::open(&path, &KEY).unwrap();
    let id = store.create_meeting("a", "done", None, None).unwrap();
    store
        .set_meeting_voices(id, "m", &[voice("1", [1.0, 0.0])])
        .unwrap();
    store.dismiss_voice_suggestion(id, "1").unwrap();
}

#[test]
fn a_wrong_suggestion_can_be_dismissed() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let first = store.create_meeting("a", "queued", None, None).unwrap();
    store
        .set_meeting_voices(first, "m", &[voice("1", [1.0, 0.0])])
        .unwrap();
    store.remember_voice(first, "1", "Anna").unwrap();
    let second = store.create_meeting("b", "queued", None, None).unwrap();
    store
        .set_meeting_voices(second, "m", &[voice("1", [1.0, 0.0])])
        .unwrap();
    assert_eq!(store.voice_suggestions(second).unwrap().len(), 1);
    store.dismiss_voice_suggestion(second, "1").unwrap();
    assert!(store.voice_suggestions(second).unwrap().is_empty());
}

#[test]
fn prints_from_another_model_arent_compared() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let first = store.create_meeting("a", "queued", None, None).unwrap();
    store
        .set_meeting_voices(first, "m", &[voice("1", [1.0, 0.0])])
        .unwrap();
    store.remember_voice(first, "1", "Anna").unwrap();
    let second = store.create_meeting("b", "queued", None, None).unwrap();
    store
        .set_meeting_voices(second, "other", &[voice("1", [1.0, 0.0])])
        .unwrap();
    assert!(store.voice_suggestions(second).unwrap().is_empty());
}

#[test]
fn deleting_a_voice_ends_its_suggestions_and_keeps_names() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let first = store.create_meeting("a", "queued", None, None).unwrap();
    store
        .set_meeting_voices(first, "m", &[voice("1", [1.0, 0.0])])
        .unwrap();
    store.set_speaker_name(first, "1", "Anna").unwrap();
    store.remember_voice(first, "1", "Anna").unwrap();
    let second = store.create_meeting("b", "queued", None, None).unwrap();
    store
        .set_meeting_voices(second, "m", &[voice("1", [1.0, 0.0])])
        .unwrap();
    assert_eq!(store.voice_suggestions(second).unwrap().len(), 1);

    let person = store.known_voices().unwrap()[0].id;
    store.delete_known_voice(person).unwrap();
    assert!(store.known_voices().unwrap().is_empty());
    assert!(store.voice_suggestions(second).unwrap().is_empty());
    assert_eq!(store.speaker_names(first).unwrap()["1"], "Anna");
}

#[test]
fn naming_someone_again_adds_to_their_voice() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    for print in [[1.0, 0.0], [0.0, 1.0]] {
        let id = store.create_meeting("a", "queued", None, None).unwrap();
        store
            .set_meeting_voices(id, "m", &[voice("1", print)])
            .unwrap();
        store.remember_voice(id, "1", "Anna").unwrap();
    }
    let known = store.known_voices().unwrap();
    assert_eq!(known.len(), 1);
    assert_eq!(known[0].seconds, 120.0);
}

#[test]
fn deleting_a_meeting_or_redoing_it_drops_its_voice_prints() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let count = |store: &Store| -> i64 {
        store
            .db
            .query_row("SELECT count(*) FROM meeting_voices", [], |row| row.get(0))
            .unwrap()
    };
    let id = store.create_meeting("a", "queued", None, None).unwrap();
    store
        .set_meeting_voices(id, "m", &[voice("1", [1.0, 0.0])])
        .unwrap();
    store.queue_again(id, None).unwrap();
    assert_eq!(count(&store), 0);
    store
        .set_meeting_voices(id, "m", &[voice("1", [1.0, 0.0])])
        .unwrap();
    store.delete_meeting(id).unwrap();
    assert_eq!(count(&store), 0);

    let other = store.create_meeting("b", "queued", None, None).unwrap();
    store
        .set_meeting_voices(other, "m", &[voice("1", [1.0, 0.0])])
        .unwrap();
    store.delete_meeting_voices().unwrap();
    assert_eq!(count(&store), 0);
}

#[test]
fn voice_prints_are_encrypted_with_the_rest() {
    let dir = temp_dir();
    let path = dir.join(DATABASE_FILE);
    let print = [0.123_456_78f32, 0.876_543_2];
    {
        let mut store = Store::open(&path, &KEY).unwrap();
        let id = store.create_meeting("a", "queued", None, None).unwrap();
        store
            .set_meeting_voices(id, "m", &[voice("1", print)])
            .unwrap();
        store.remember_voice(id, "1", "Einmaliger Name").unwrap();
    }
    let raw = fs::read(&path).unwrap();
    let bytes = print_to_bytes(&print);
    assert!(!raw.windows(bytes.len()).any(|w| w == &bytes[..]));
    assert!(!raw.windows(15).any(|w| w == b"Einmaliger Name"));
}

const WITH_TASKS: &str = "## Zusammenfassung\nKurz.\n\n## Beschlüsse\n- Mira: entscheidet\n\n## Aufgaben\n- Mira: Unterlagen, bis Freitag\n- Tobias: Angebot\n\n## Offene Fragen\n- Keine";

fn what_is_listed(store: &Store) -> Vec<String> {
    store
        .tasks()
        .unwrap()
        .into_iter()
        .map(|task| task.what)
        .collect()
}

#[test]
fn a_summarys_tasks_are_listed_with_their_meeting() {
    let dir = temp_dir();
    let store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let id = store.create_meeting("Runde", "queued", None, None).unwrap();
    assert!(store.tasks().unwrap().is_empty());
    store.set_summary(id, WITH_TASKS, false).unwrap();
    let tasks = store.tasks().unwrap();
    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[0].meeting, Some((id, "Runde".to_string())));
    assert_eq!(
        (
            tasks[0].who.as_str(),
            tasks[0].what.as_str(),
            tasks[0].due.as_str()
        ),
        ("Mira", "Unterlagen", "bis Freitag")
    );
    assert!(!tasks[0].done);
}

#[test]
fn a_task_added_by_hand_stays_whatever_happens_to_meetings() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let id = store.create_meeting("a", "queued", None, None).unwrap();
    store.set_summary(id, WITH_TASKS, false).unwrap();
    store.add_task("Clara", "Liste", "Montag").unwrap();
    store
        .set_summary(id, "## Aufgaben\n- Keine", false)
        .unwrap();
    store.queue_again(id, None).unwrap();
    store.delete_meeting(id).unwrap();
    let tasks = store.tasks().unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].meeting, None);
    assert_eq!(
        (
            tasks[0].who.as_str(),
            tasks[0].what.as_str(),
            tasks[0].due.as_str()
        ),
        ("Clara", "Liste", "Montag")
    );
}

#[test]
fn a_task_can_be_ticked_changed_and_deleted() {
    let dir = temp_dir();
    let store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let id = store.add_task("", "Liste", "").unwrap();

    store.set_task_done(id, true).unwrap();
    assert!(store.tasks().unwrap()[0].done);
    store.set_task_done(id, false).unwrap();
    assert!(!store.tasks().unwrap()[0].done);

    store
        .update_task(id, "Clara", "Neue Liste", "Montag")
        .unwrap();
    let task = store.tasks().unwrap().remove(0);
    assert_eq!(
        (task.who.as_str(), task.what.as_str(), task.due.as_str()),
        ("Clara", "Neue Liste", "Montag")
    );

    store.delete_task(id).unwrap();
    assert!(store.tasks().unwrap().is_empty());
    let rows: i64 = store
        .db
        .query_row("SELECT count(*) FROM tasks", [], |row| row.get(0))
        .unwrap();
    assert_eq!(rows, 0, "one added by hand needs no mark");
}

#[test]
fn a_deleted_task_from_a_summary_keeps_only_its_source_line() {
    let dir = temp_dir();
    let store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let id = store.create_meeting("a", "queued", None, None).unwrap();
    store
        .set_summary(id, "## Aufgaben\n- Mira: Unterlagen", false)
        .unwrap();
    let task = store.tasks().unwrap()[0].id;
    store.delete_task(task).unwrap();
    assert!(store.tasks().unwrap().is_empty());
    let left: (String, String) = store
        .db
        .query_row("SELECT what, source FROM tasks", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!(left, (String::new(), "Mira: Unterlagen".to_string()));

    // A deleted task can't be changed back into view.
    store.set_task_done(task, true).unwrap();
    store.update_task(task, "x", "y", "z").unwrap();
    assert!(store.tasks().unwrap().is_empty());
}

fn summary_of(tasks: &[&str]) -> String {
    let list: Vec<String> = tasks.iter().map(|task| format!("- {task}")).collect();
    format!("## Aufgaben\n{}", list.join("\n"))
}

fn with_summary(store: &Store, tasks: &[&str]) -> i64 {
    let id = store.create_meeting("a", "queued", None, None).unwrap();
    store.set_summary(id, &summary_of(tasks), false).unwrap();
    id
}

#[test]
fn summarizing_again_makes_no_second_copies() {
    let dir = temp_dir();
    let store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let id = with_summary(&store, &["Mira: Unterlagen schicken", "Tobias: Angebot"]);
    let before = store.tasks().unwrap();
    store
        .set_summary(
            id,
            &summary_of(&[
                "Tobias: Angebot",
                "Mira: Schickt die Unterlagen, bis Freitag",
            ]),
            false,
        )
        .unwrap();
    let after = store.tasks().unwrap();
    assert_eq!(after.len(), 2);
    // The same tasks, in the summary's newest words.
    assert_eq!(after[0].id, before[0].id);
    assert_eq!(after[0].what, "Schickt die Unterlagen");
    assert_eq!(after[0].due, "bis Freitag");
}

#[test]
fn summarizing_again_keeps_ticks_changes_and_deletions() {
    let dir = temp_dir();
    let store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let id = with_summary(
        &store,
        &["Mira: Unterlagen", "Tobias: Angebot", "Clara: Raum buchen"],
    );
    let tasks = store.tasks().unwrap();
    store.set_task_done(tasks[0].id, true).unwrap();
    store
        .update_task(tasks[1].id, "Tobias", "Mein eigener Text", "morgen")
        .unwrap();
    store.delete_task(tasks[2].id).unwrap();

    store
        .set_summary(
            id,
            &summary_of(&[
                "Mira: Unterlagen schicken",
                "Tobias: Angebot",
                "Clara: Raum buchen",
            ]),
            false,
        )
        .unwrap();
    let after = store.tasks().unwrap();
    assert_eq!(after.len(), 2, "the deleted one stays deleted");
    let mira = after.iter().find(|task| task.who == "Mira").unwrap();
    assert!(mira.done);
    assert_eq!(mira.what, "Unterlagen schicken");
    let tobias = after.iter().find(|task| task.who == "Tobias").unwrap();
    assert_eq!(tobias.what, "Mein eigener Text");
    assert_eq!(tobias.due, "morgen");

    // Still recognized by the summary's words, not the user's, a second time around.
    store
        .set_summary(id, &summary_of(&["Tobias: Angebot"]), false)
        .unwrap();
    assert_eq!(store.tasks().unwrap().len(), 2);
}

#[test]
fn a_task_no_longer_named_goes_unless_its_been_touched() {
    let dir = temp_dir();
    let store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let id = with_summary(
        &store,
        &["Mira: Unterlagen", "Tobias: Angebot", "Clara: Raum buchen"],
    );
    let tasks = store.tasks().unwrap();
    store.set_task_done(tasks[0].id, true).unwrap();
    store
        .update_task(tasks[1].id, "Tobias", "Angebot neu", "")
        .unwrap();

    store
        .set_summary(id, &summary_of(&["Jan: Neue Aufgabe"]), false)
        .unwrap();
    let mut left: Vec<String> = store
        .tasks()
        .unwrap()
        .into_iter()
        .map(|task| task.who)
        .collect();
    left.sort();
    assert_eq!(left, ["Jan", "Mira", "Tobias"]);
}

#[test]
fn processing_a_meeting_again_keeps_what_the_user_did() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let id = with_summary(&store, &["Mira: Unterlagen", "Tobias: Angebot"]);
    let done = store.tasks().unwrap()[0].id;
    store.set_task_done(done, true).unwrap();
    store.queue_again(id, None).unwrap();
    let left = store.tasks().unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].id, done);
}

#[test]
fn a_ticked_task_is_found_again_after_processing_the_meeting_again() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let id = with_summary(&store, &["Speaker 2: Unterlagen"]);
    store.set_speaker_name(id, "2", "Mira").unwrap();
    let task = store.tasks().unwrap()[0].id;
    store.set_task_done(task, true).unwrap();

    store.queue_again(id, None).unwrap();
    store
        .set_summary(id, &summary_of(&["Speaker 2: Unterlagen"]), false)
        .unwrap();
    let tasks = store.tasks().unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].id, task);
    assert!(tasks[0].done);
}

#[test]
fn naming_a_speaker_names_their_tasks_and_the_next_summary_finds_them() {
    let dir = temp_dir();
    let store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let id = with_summary(&store, &["Speaker 2: Unterlagen", "Speaker 1: Angebot"]);
    let task = store
        .tasks()
        .unwrap()
        .into_iter()
        .find(|task| task.who == "Speaker 2")
        .unwrap();
    store.set_task_done(task.id, true).unwrap();

    store.set_speaker_name(id, "2", "Mira").unwrap();
    let named = store.tasks().unwrap();
    let mira = named.iter().find(|t| t.id == task.id).unwrap();
    assert_eq!(mira.who, "Mira");
    assert!(named.iter().any(|t| t.who == "Speaker 1"));

    // A second name replaces the first.
    store.set_speaker_name(id, "2", "Anna").unwrap();
    store
        .set_summary(
            id,
            &summary_of(&["Anna: Unterlagen", "Speaker 1: Angebot"]),
            false,
        )
        .unwrap();
    let again = store.tasks().unwrap();
    assert_eq!(again.len(), 2);
    let anna = again.iter().find(|t| t.who == "Anna").unwrap();
    assert_eq!(anna.id, task.id);
    assert!(anna.done);
}

#[test]
fn naming_a_speaker_finds_them_under_the_new_label_too() {
    let dir = temp_dir();
    let store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let id = with_summary(&store, &["Sprecher 2: Unterlagen"]);
    store.set_speaker_name(id, "2", "Mira").unwrap();
    assert_eq!(store.tasks().unwrap()[0].who, "Mira");
}

#[test]
fn naming_a_speaker_leaves_a_changed_task_as_the_user_wrote_it() {
    let dir = temp_dir();
    let store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let id = with_summary(&store, &["Speaker 2: Unterlagen"]);
    let task = store.tasks().unwrap()[0].id;
    store
        .update_task(task, "Das Team", "Unterlagen", "")
        .unwrap();
    store.set_speaker_name(id, "2", "Mira").unwrap();
    assert_eq!(store.tasks().unwrap()[0].who, "Das Team");
    store
        .set_summary(id, &summary_of(&["Mira: Unterlagen"]), false)
        .unwrap();
    assert_eq!(store.tasks().unwrap().len(), 1);
}

#[test]
fn deleting_a_meeting_takes_its_tasks_with_it() {
    let dir = temp_dir();
    let store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let id = store.create_meeting("a", "queued", None, None).unwrap();
    let other = store.create_meeting("b", "queued", None, None).unwrap();
    store.set_summary(id, WITH_TASKS, false).unwrap();
    store
        .set_summary(other, "## Aufgaben\n- Clara: Liste", false)
        .unwrap();
    store.delete_meeting(id).unwrap();
    assert_eq!(what_is_listed(&store), ["Liste"]);
}

#[test]
fn summaries_from_before_the_list_are_read_once() {
    let dir = temp_dir();
    let path = dir.join(DATABASE_FILE);
    {
        let store = Store::open(&path, &KEY).unwrap();
        let id = store.create_meeting("a", "queued", None, None).unwrap();
        store.set_summary(id, WITH_TASKS, false).unwrap();
        // As an older version left it: a summary, and neither tasks nor the mark.
        store.db.execute("DELETE FROM tasks", []).unwrap();
        store
            .db
            .execute(
                "DELETE FROM settings WHERE key = ?1",
                [OLD_SUMMARIES_READ_SETTING],
            )
            .unwrap();
    }
    let store = Store::open(&path, &KEY).unwrap();
    assert_eq!(store.tasks().unwrap().len(), 2);

    // And only once, so that a list changed by hand stays as it is at the next start.
    store.db.execute("DELETE FROM tasks", []).unwrap();
    drop(store);
    let store = Store::open(&path, &KEY).unwrap();
    assert!(store.tasks().unwrap().is_empty());
}

#[test]
fn tasks_are_encrypted_with_the_rest() {
    let dir = temp_dir();
    let path = dir.join(DATABASE_FILE);
    {
        let store = Store::open(&path, &KEY).unwrap();
        let id = store.create_meeting("a", "queued", None, None).unwrap();
        store
            .set_summary(id, "## Aufgaben\n- Mira: Einmalige Aufgabe", false)
            .unwrap();
        assert_eq!(what_is_listed(&store), ["Einmalige Aufgabe"]);
    }
    let raw = fs::read(&path).unwrap();
    assert!(!raw.windows(17).any(|w| w == b"Einmalige Aufgabe"));
}

#[test]
fn processing_a_meeting_again_drops_tasks_from_its_old_transcript() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let id = store.create_meeting("a", "queued", None, None).unwrap();
    store.set_summary(id, WITH_TASKS, false).unwrap();
    store.queue_again(id, None).unwrap();
    assert!(store.tasks().unwrap().is_empty());
    store.set_summary(id, WITH_TASKS, false).unwrap();
    store.finish_meeting(id, &[]).unwrap();
    assert!(store.tasks().unwrap().is_empty());
}

#[test]
fn a_word_is_corrected_all_through_one_meeting_only() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let said = |text: &str| Utterance {
        start: 0.0,
        end: 1.0,
        speaker: "1".to_string(),
        text: text.to_string(),
    };
    let first = store.create_meeting("a", "queued", None, None).unwrap();
    let second = store.create_meeting("b", "queued", None, None).unwrap();
    store
        .finish_meeting(
            first,
            &[
                said("Frau Maier kommt."),
                said("frau maier geht"),
                said("Maierhof"),
            ],
        )
        .unwrap();
    store.finish_meeting(second, &[said("Frau Maier")]).unwrap();
    store.set_summary(first, "Zusammenfassung", false).unwrap();

    assert_eq!(store.correct_word(first, "Maier", "Meyer").unwrap(), 2);
    let texts: Vec<String> = store
        .utterances(first)
        .unwrap()
        .into_iter()
        .map(|u| u.text)
        .collect();
    assert_eq!(texts, ["Frau Meyer kommt.", "frau Meyer geht", "Maierhof"]);
    assert_eq!(store.utterances(second).unwrap()[0].text, "Frau Maier");
    assert!(store.summary(first).unwrap().unwrap().1);
}

#[test]
fn a_word_that_isnt_there_changes_nothing() {
    let dir = temp_dir();
    let mut store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    let id = store.create_meeting("a", "queued", None, None).unwrap();
    store.set_summary(id, "Zusammenfassung", false).unwrap();
    assert_eq!(store.correct_word(id, "Maier", "Meyer").unwrap(), 0);
    assert!(!store.summary(id).unwrap().unwrap().1);
}

#[test]
fn a_rewrite_keeps_what_was_said_and_both_can_be_found() {
    let dir = temp_dir();
    let store = Store::open(&dir.join(DATABASE_FILE), &KEY).unwrap();
    store
        .add_rewritten_history(
            "Ich komme später.",
            "Ähm ich komme äh später",
            1.0,
            0.1,
            "NPU",
        )
        .unwrap();
    store.add_history("Ohne Änderung", 1.0, 0.1, "NPU").unwrap();
    let rewritten = &store.history("später.", 10).unwrap()[0];
    assert_eq!(
        rewritten.original.as_deref(),
        Some("Ähm ich komme äh später")
    );
    assert_eq!(
        store.history("äh", 10).unwrap()[0].text,
        "Ich komme später."
    );
    assert_eq!(store.history("Ohne", 10).unwrap()[0].original, None);
}

#[test]
fn a_database_from_before_rewriting_gets_the_new_column() {
    let path = temp_dir().join(DATABASE_FILE);
    {
        let old = Connection::open(&path).unwrap();
        apply_key(&old, &KEY).unwrap();
        old.execute_batch(
            "CREATE TABLE history (id INTEGER PRIMARY KEY, created_at REAL NOT NULL, text TEXT NOT NULL, audio_seconds REAL NOT NULL, process_seconds REAL NOT NULL, device TEXT NOT NULL);
             INSERT INTO history (created_at, text, audio_seconds, process_seconds, device) VALUES (1, 'Alt', 1, 1, 'CPU');",
        )
        .unwrap();
    }
    let store = Store::open(&path, &KEY).unwrap();
    let entry = &store.history("", 10).unwrap()[0];
    assert_eq!(entry.text, "Alt");
    assert_eq!(entry.original, None);
}

#[test]
fn a_shorter_phrase_applies_when_the_longer_one_runs_into_a_word() {
    let words = entries(&[("foo bar", "LANG"), ("foo", "KURZ")]);
    assert_eq!(apply_dictionary("foo barx", &words), "KURZ barx");
    assert_eq!(apply_dictionary("foo bar x", &words), "LANG x");
    assert_eq!(apply_dictionary("xfoo foo", &words), "xfoo KURZ");
    assert_eq!(apply_dictionary("Grüße foo", &words), "Grüße KURZ");
    assert_eq!(apply_dictionary("foofoo", &words), "foofoo");
    assert_eq!(apply_dictionary("foo", &entries(&[("", "x")])), "foo");
}

fn entries(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

fn u(text: &str) -> Utterance {
    Utterance {
        start: 1.0,
        end: 2.0,
        speaker: "1".into(),
        text: text.into(),
    }
}

#[test]
fn dictionary_matches_whole_words_ignoring_case() {
    let result = apply_dictionary(
        "Das ist Ki Wi und wa, aber nicht Wasser.",
        &entries(&[("ki wi", "Kiwi"), ("wa", "WA")]),
    );
    assert_eq!(result, "Das ist Kiwi und WA, aber nicht Wasser.");
}

#[test]
fn dictionary_handles_umlauts_and_regex_characters() {
    assert_eq!(
        apply_dictionary("Grüße an müller.", &entries(&[("müller", "Müller")])),
        "Grüße an Müller."
    );
    assert_eq!(
        apply_dictionary("C++ ist gut", &entries(&[("c++", "C plus plus")])),
        "C plus plus ist gut"
    );
    assert_eq!(apply_dictionary("unverändert", &[]), "unverändert");
}

#[test]
fn dictionary_prefers_longer_phrases() {
    let result = apply_dictionary(
        "Hallo Welt",
        &entries(&[("hallo", "Servus"), ("hallo welt", "Grüß Gott")]),
    );
    assert_eq!(result, "Grüß Gott");
}

#[test]
fn store_round_trip() {
    let store = Store::open(&temp_dir().join("t.db"), &KEY).unwrap();
    store.add_history("Guten Morgen", 1.0, 0.1, "NPU").unwrap();
    store.add_history("100% fertig", 1.0, 0.1, "NPU").unwrap();
    assert_eq!(
        store.history("morgen", 500).unwrap()[0].text,
        "Guten Morgen"
    );
    assert_eq!(store.history("%", 500).unwrap()[0].text, "100% fertig");
    assert_eq!(store.history("%", 500).unwrap().len(), 1);
    let id = store.history("morgen", 500).unwrap()[0].id;
    store.delete_history(id).unwrap();
    assert_eq!(store.history("", 500).unwrap().len(), 1);

    store.set_word("Foo", "a").unwrap();
    store.set_word("foo", "b").unwrap();
    assert_eq!(store.dictionary().unwrap(), entries(&[("Foo", "b")]));
    store.delete_word("FOO").unwrap();
    assert!(store.dictionary().unwrap().is_empty());

    assert_eq!(store.setting("hotkey", "F9").unwrap(), "F9");
    store.set_setting("hotkey", "F8").unwrap();
    assert_eq!(store.setting("hotkey", "F9").unwrap(), "F8");
}

#[test]
fn meeting_round_trip() {
    let mut store = Store::open(&temp_dir().join("t.db"), &KEY).unwrap();
    let id = store
        .create_meeting("Jour fixe", "recording", None, None)
        .unwrap();
    assert_eq!(store.unfinished_meetings().unwrap()[0].id, id);
    store
        .finish_meeting(id, &[u("Das Angebot ist fertig")])
        .unwrap();
    assert!(store.unfinished_meetings().unwrap().is_empty());
    assert_eq!(store.meeting(id).unwrap().unwrap().state, "done");
    assert_eq!(store.meetings("angebot").unwrap()[0].id, id);
    assert_eq!(store.meetings("jour").unwrap()[0].id, id);
    assert!(store.meetings("nichts").unwrap().is_empty());
    store.set_speaker_name(id, "1", "Anna").unwrap();
    store.set_speaker_name(id, "1", "Berta").unwrap();
    assert_eq!(store.speaker_names(id).unwrap()["1"], "Berta");
    store.delete_meeting(id).unwrap();
    assert!(store.utterances(id).unwrap().is_empty());
    assert!(store.speaker_names(id).unwrap().is_empty());
}

#[test]
fn meeting_ids_are_never_reused() {
    let path = temp_dir().join("t.db");
    let store = Store::open(&path, &KEY).unwrap();
    let first = store.create_meeting("A", "done", None, None).unwrap();
    let second = store.create_meeting("B", "done", None, None).unwrap();
    assert_eq!(second, first + 1);
    store.delete_meeting(second).unwrap();
    let third = store.create_meeting("C", "done", None, None).unwrap();
    assert_eq!(third, second + 1);
    drop(store);
    let store = Store::open(&path, &KEY).unwrap();
    store.delete_meeting(third).unwrap();
    assert_eq!(
        store.create_meeting("D", "done", None, None).unwrap(),
        third + 1
    );
}

#[test]
fn queue_again_resets_state_and_names() {
    let mut store = Store::open(&temp_dir().join("t.db"), &KEY).unwrap();
    let id = store.create_meeting("A", "done", None, None).unwrap();
    store.set_speaker_name(id, "1", "Anna").unwrap();
    store.set_summary(id, "x", false).unwrap();
    store.queue_again(id, Some(2)).unwrap();
    let meeting = store.meeting(id).unwrap().unwrap();
    assert_eq!(
        (meeting.state.as_str(), meeting.num_speakers),
        ("queued", Some(2))
    );
    assert!(store.speaker_names(id).unwrap().is_empty());
    assert!(store.summary(id).unwrap().is_none());
}

#[test]
fn database_holds_no_plaintext_and_reads_back() {
    let path = temp_dir().join("t.db");
    let mut store = Store::open(&path, &KEY).unwrap();
    store.add_history(SECRET, 1.0, 1.0, "NPU").unwrap();
    let id = store.create_meeting(SECRET, "done", None, None).unwrap();
    store.finish_meeting(id, &[u(SECRET)]).unwrap();
    store.set_word(SECRET, SECRET).unwrap();
    drop(store);
    let raw = fs::read(&path).unwrap();
    let contains = |needle: &[u8]| raw.windows(needle.len()).any(|w| w == needle);
    assert!(
        !contains(SECRET.as_bytes()) && !contains(b"SQLite format 3") && !contains(b"utterances")
    );
    let again = Store::open(&path, &KEY).unwrap();
    assert_eq!(again.history("vertraulich", 500).unwrap()[0].text, SECRET);
    assert_eq!(again.utterances(id).unwrap()[0].text, SECRET);
}

#[test]
fn wrong_key_cant_open_the_database() {
    let path = temp_dir().join("t.db");
    Store::open(&path, &KEY)
        .unwrap()
        .set_word("a", "b")
        .unwrap();
    let error = Store::open(&path, &OTHER).err().unwrap();
    assert!(error.downcast_ref::<KeyUnavailable>().is_some());
}

fn plain_db(path: &Path) {
    let db = Connection::open(path).unwrap();
    db.execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
        .unwrap();
    db.execute("INSERT INTO settings VALUES ('a', ?1)", [SECRET])
        .unwrap();
}

fn assert_recovered(path: &Path) {
    let store = Store::open(path, &KEY).unwrap();
    assert_eq!(store.setting("a", "").unwrap(), SECRET);
    drop(store);
    let raw = fs::read(path).unwrap();
    assert!(!raw.windows(SECRET.len()).any(|w| w == SECRET.as_bytes()));
    let names: Vec<_> = fs::read_dir(path.parent().unwrap())
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(names, vec![path.file_name().unwrap()]);
}

#[test]
fn existing_plaintext_database_is_converted_and_removed() {
    let path = temp_dir().join(DATABASE_FILE);
    plain_db(&path);
    assert!(is_plain_database(&path));
    assert_recovered(&path);
}

#[test]
fn a_crash_at_either_swap_or_before_wiping_loses_nothing() {
    // Each stage of the conversion, as a crash would leave the files on disk.
    let scenarios: [fn(&Path); 3] = [
        // After the plaintext moved aside, before the encrypted copy moved in.
        |path| {
            let encrypted = path.with_extension("seed");
            plain_db(&encrypted);
            encrypt_database(&encrypted, &KEY).unwrap();
            plain_db(path);
            fs::rename(path, path.with_extension("plaintext")).unwrap();
            fs::rename(&encrypted, path.with_extension("encrypting")).unwrap();
        },
        // After both swaps, before the plaintext was wiped.
        |path| {
            let plain = path.with_extension("plaintext");
            plain_db(&plain);
            plain_db(path);
            encrypt_database(path, &KEY).unwrap();
        },
        // Halfway through wiping.
        |path| {
            plain_db(path);
            encrypt_database(path, &KEY).unwrap();
            fs::write(path.with_extension("plaintext"), vec![0u8; 100]).unwrap();
        },
    ];
    for scenario in scenarios {
        let path = temp_dir().join(DATABASE_FILE);
        scenario(&path);
        assert_recovered(&path);
    }
}

#[test]
fn summary_is_encrypted_searchable_and_follows_the_transcript() {
    let path = temp_dir().join("t.db");
    let mut store = Store::open(&path, &KEY).unwrap();
    let id = store
        .create_meeting("Jour fixe", "done", None, None)
        .unwrap();
    store.finish_meeting(id, &[u("Hallo")]).unwrap();
    assert!(store.summary(id).unwrap().is_none());
    store
        .set_summary(id, "Vertrauliche Zusammenfassung", false)
        .unwrap();
    assert_eq!(store.meetings("vertrauliche").unwrap()[0].id, id);
    drop(store);
    let raw = fs::read(&path).unwrap();
    assert!(!raw.windows(12).any(|w| {
        w == b"Vertraulich"
            .as_slice()
            .iter()
            .chain(b"e")
            .copied()
            .collect::<Vec<u8>>()
    }));
    let mut store = Store::open(&path, &KEY).unwrap();
    store.set_speaker_name(id, "1", "Anna").unwrap();
    assert!(store.summary(id).unwrap().unwrap().1);
    store.set_summary(id, "Neu", false).unwrap();
    assert_eq!(
        store.summary(id).unwrap().unwrap(),
        ("Neu".to_string(), false)
    );
    store.set_summary(id, "Alt", true).unwrap();
    assert!(store.summary(id).unwrap().unwrap().1);
    store.finish_meeting(id, &[u("Anders")]).unwrap();
    assert!(store.summary(id).unwrap().is_none());
    store.set_summary(id, "Neu", false).unwrap();
    store.delete_meeting(id).unwrap();
    assert!(store.summary(id).unwrap().is_none());
}
