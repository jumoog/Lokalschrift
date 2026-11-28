//! Processing a recorded meeting: speakers in each track, a transcript of every turn or of every
//! stretch of speech given to its speakers, echo removed.
//!
//! With no system audio, as in a meeting around a table, the mic track is separated into speakers
//! instead of being labelled as you.

use crate::audio_math::SAMPLE_RATE;
use crate::diarize::{Diarizer, VOICE_PRINT_SECONDS};
use crate::meetings::{
    ME, MERGE_GAP_SECONDS, MIC_FILE, MIN_TURN_SECONDS, Phrase, SYSTEM_FILE, Turn, Utterance,
    VoicePrint, assign_phrases, has_sound, mark_without_real_speech, merge_turns, number_speakers,
    real_speech, remove_echo, speech_spans,
};
use crate::secure::read_audio;
use anyhow::Result;
use std::path::Path;

pub trait FindTurns {
    fn turns(
        &mut self,
        audio: &[f32],
        num_speakers: Option<i64>,
        on_progress: &mut dyn FnMut(f64),
    ) -> Result<Vec<Turn>>;

    /// What each speaker sounds like, if this can tell.
    fn prints(&mut self, _audio: &[f32], _turns: &[Turn]) -> Result<Vec<VoicePrint>> {
        Ok(Vec::new())
    }
}

/// How to process a meeting.
#[derive(Clone, Copy, Default)]
pub struct Options {
    /// How many people spoke, if the user said.
    pub num_speakers: Option<i64>,
    /// Fail rather than carry on if an audio track can't be read in full.
    pub require_complete: bool,
    /// Also make voice prints of the speakers.
    pub want_voices: bool,
}

/// What processing a meeting produces.
pub struct Processed {
    pub utterances: Vec<Utterance>,
    /// Voice prints of the speakers, if they were asked for, including you on a call.
    pub voices: Vec<VoicePrint>,
}

impl FindTurns for Diarizer {
    fn turns(
        &mut self,
        audio: &[f32],
        num_speakers: Option<i64>,
        on_progress: &mut dyn FnMut(f64),
    ) -> Result<Vec<Turn>> {
        Diarizer::turns(self, audio, num_speakers, on_progress)
    }

    fn prints(&mut self, audio: &[f32], turns: &[Turn]) -> Result<Vec<VoicePrint>> {
        self.voice_prints(audio, turns, VOICE_PRINT_SECONDS)
    }
}

/// How a meeting's speech becomes text.
pub enum Transcriber<'a> {
    /// Each speaker's turn on its own.
    Turns(&'a mut dyn FnMut(Vec<f32>) -> Result<String>),
    /// Each stretch of speech whole, whoever speaks, as phrases with their times, which then go to
    /// the speakers whose turns cover them. The speech model hears whole sentences instead of a
    /// short turn alone.
    Phrases(&'a mut dyn FnMut(Vec<f32>) -> Result<Vec<Phrase>>),
}

/// Turn a meeting's audio files into a transcript, ordered by time, one speaker turn at a time.
///
/// `num_speakers` is how many people speak in total, you included. `None` estimates it.
/// `require_complete` rejects cut-off audio, for tracks known to have closed properly.
pub fn process_meeting(
    directory: &Path,
    diarizer: &mut dyn FindTurns,
    transcribe: &mut dyn FnMut(Vec<f32>) -> Result<String>,
    on_progress: &mut dyn FnMut(String),
    audio_key: &[u8; 32],
    options: Options,
) -> Result<Processed> {
    process_meeting_with(
        directory,
        diarizer,
        Transcriber::Turns(transcribe),
        on_progress,
        audio_key,
        options,
    )
}

/// `process_meeting`, writing the speech as `transcriber` says.
pub fn process_meeting_with(
    directory: &Path,
    diarizer: &mut dyn FindTurns,
    mut transcriber: Transcriber<'_>,
    on_progress: &mut dyn FnMut(String),
    audio_key: &[u8; 32],
    options: Options,
) -> Result<Processed> {
    let Options {
        num_speakers,
        require_complete,
        want_voices,
    } = options;
    let mic = read_audio(&directory.join(MIC_FILE), audio_key, require_complete)?;
    let system = read_audio(&directory.join(SYSTEM_FILE), audio_key, require_complete)?;
    let mic_sound = has_sound(&mic, SAMPLE_RATE);
    let system_sound = has_sound(&system, SAMPLE_RATE);

    let mut diarize =
        |audio: &[f32], sound: bool, label: &str, count: Option<i64>| -> Result<Vec<Turn>> {
            if !sound {
                return Ok(Vec::new());
            }
            on_progress(format!("Sprecher werden getrennt ({label})…"));
            let mut report = |share: f64| {
                on_progress(format!(
                    "Sprecher werden getrennt ({label}): {:.0} %",
                    share * 100.0
                ))
            };
            diarizer.turns(audio, count, &mut report)
        };

    // On a call, you are on the mic, so the system audio holds everyone else.
    let others = match num_speakers {
        Some(count) if mic_sound && system_sound => Some((count - 1).max(1)),
        other => other,
    };
    let system_turns = number_speakers(&diarize(&system, system_sound, "Systemton", others)?);
    let mic_turns: Vec<Turn> = if system_turns.is_empty() {
        // In the room: everyone is on the mic.
        number_speakers(&diarize(&mic, mic_sound, "Mikrofon", num_speakers)?)
    } else {
        // A call: the mic is you, however it clusters, so one speaker is all it can hold.
        diarize(&mic, mic_sound, "Mikrofon", Some(1))?
            .into_iter()
            .map(|turn| Turn {
                speaker: ME.to_string(),
                ..turn
            })
            .collect()
    };

    let tracks = [
        (&mic, merge_turns(&mic_turns, MERGE_GAP_SECONDS)),
        (&system, merge_turns(&system_turns, MERGE_GAP_SECONDS)),
    ];
    // What's written at once: each turn, or each stretch of speech across turns.
    let by_spans = matches!(transcriber, Transcriber::Phrases(_));
    let pieces: Vec<Vec<(f64, f64)>> = tracks
        .iter()
        .map(|(_, turns)| {
            if by_spans {
                speech_spans(turns, MERGE_GAP_SECONDS)
            } else {
                turns.iter().map(|turn| (turn.start, turn.end)).collect()
            }
        })
        .collect();
    let total: usize = pieces.iter().map(Vec::len).sum();
    let mut done = 0;
    let mut results: Vec<Vec<Utterance>> = Vec::with_capacity(2);
    for ((audio, turns), pieces) in tracks.iter().zip(&pieces) {
        let mut utterances = Vec::new();
        for (index, &(from, to)) in pieces.iter().enumerate() {
            done += 1;
            on_progress(format!("Transcribing {done} of {total}"));
            if to - from < MIN_TURN_SECONDS {
                continue;
            }
            let start = ((from * SAMPLE_RATE as f64) as usize).min(audio.len());
            let end = ((to * SAMPLE_RATE as f64) as usize).clamp(start, audio.len());
            let samples = audio[start..end].to_vec();
            match &mut transcriber {
                Transcriber::Turns(transcribe) => {
                    let text = transcribe(samples)?;
                    let text = text.trim();
                    if !text.is_empty() {
                        utterances.push(Utterance {
                            start: from,
                            end: to,
                            speaker: turns[index].speaker.clone(),
                            text: text.to_string(),
                        });
                    }
                }
                Transcriber::Phrases(write) => {
                    let phrases: Vec<Phrase> = write(samples)?
                        .into_iter()
                        .map(|phrase| Phrase {
                            start: from + phrase.start,
                            end: from + phrase.end,
                            text: phrase.text,
                        })
                        .collect();
                    utterances.extend(assign_phrases(&phrases, turns, MERGE_GAP_SECONDS));
                }
            }
        }
        results.push(utterances);
    }
    let theirs = results.pop().unwrap_or_default();
    let mut mine = results.pop().unwrap_or_default();
    if !theirs.is_empty() {
        mine = remove_echo(&mine, &theirs);
    }

    let mut voices = Vec::new();
    if want_voices {
        // Only real speech, and on a call only what's left once echoes are gone, so that neither a
        // filler stretched over silence nor a loudspeaker's voices are taken for someone's voice.
        for (audio, utterances) in [(&system, &theirs), (&mic, &mine)] {
            // A transcript without voice prints is still a transcript.
            // Only that it happened: an error's message can hold file names.
            match diarizer.prints(audio, &real_speech(utterances)) {
                Ok(found) => {
                    voices.extend(found);
                    mark_without_real_speech(&mut voices, utterances);
                }
                Err(_) => crate::log::warn("couldn't make voice prints"),
            }
        }
    }

    mine.extend(theirs);
    mine.sort_by(|a, b| a.start.total_cmp(&b.start));
    Ok(Processed {
        utterances: mine,
        voices,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meetings::UNASSIGNED;
    use crate::secure::AudioWriter;
    use crate::test_support::temp_dir;

    const KEY: [u8; 32] = [6; 32];

    fn speech(path: &Path) {
        let samples: Vec<f32> = (0..4 * SAMPLE_RATE)
            .map(|i| (i as f32 / 10.0).sin() * 0.2)
            .collect();
        let mut writer = AudioWriter::create(path, &KEY).unwrap();
        writer.write_samples(&samples).unwrap();
        writer.close().unwrap();
    }

    #[derive(Default)]
    struct Fake {
        counts: Vec<Option<i64>>,
    }

    impl FindTurns for Fake {
        fn turns(
            &mut self,
            _: &[f32],
            count: Option<i64>,
            _: &mut dyn FnMut(f64),
        ) -> Result<Vec<Turn>> {
            self.counts.push(count);
            Ok(vec![
                Turn {
                    start: 0.0,
                    end: 1.0,
                    speaker: "4".into(),
                },
                Turn {
                    start: 2.0,
                    end: 3.0,
                    speaker: "9".into(),
                },
            ])
        }
    }

    fn run(
        dir: &Path,
        fake: &mut Fake,
        answers: &[&str],
        count: Option<i64>,
    ) -> Vec<(String, String)> {
        let mut answers: Vec<String> = answers.iter().rev().map(|a| a.to_string()).collect();
        process_meeting(
            dir,
            fake,
            &mut |_| Ok(answers.pop().unwrap_or_else(|| "x".into())),
            &mut |_| {},
            &KEY,
            Options {
                num_speakers: count,
                ..Options::default()
            },
        )
        .unwrap()
        .utterances
        .into_iter()
        .map(|u| (u.speaker, u.text))
        .collect()
    }

    fn pairs(items: &[(&str, &str)]) -> Vec<(String, String)> {
        items
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    /// Says which speakers it was asked for prints of.
    struct WithPrints;

    impl FindTurns for WithPrints {
        fn turns(
            &mut self,
            _: &[f32],
            _: Option<i64>,
            _: &mut dyn FnMut(f64),
        ) -> Result<Vec<Turn>> {
            Fake::default().turns(&[], None, &mut |_| {})
        }

        fn prints(&mut self, _: &[f32], turns: &[Turn]) -> Result<Vec<VoicePrint>> {
            Ok(turns
                .iter()
                .map(|turn| VoicePrint {
                    speaker: turn.speaker.clone(),
                    seconds: 1.0,
                    print: Vec::new(),
                })
                .collect())
        }
    }

    fn voices_of(dir: &Path, want: bool) -> Vec<String> {
        voices_with(dir, want, false)
    }

    /// Who voice prints were made of. With an echo, the microphone repeats what the system audio says.
    fn voices_with(dir: &Path, want: bool, echo: bool) -> Vec<String> {
        let mut said = 0;
        let mut names: Vec<String> = process_meeting(
            dir,
            &mut WithPrints,
            &mut |_| {
                said += 1;
                Ok(if echo {
                    "x y z".to_string()
                } else {
                    format!("a{said} b{said} c{said}")
                })
            },
            &mut |_| {},
            &KEY,
            Options {
                want_voices: want,
                ..Options::default()
            },
        )
        .unwrap()
        .voices
        .into_iter()
        .map(|voice| voice.speaker)
        .collect();
        names.dedup();
        names
    }

    /// Finds speakers, but can't tell what they sound like.
    struct FailingPrints;

    impl FindTurns for FailingPrints {
        fn turns(
            &mut self,
            _: &[f32],
            _: Option<i64>,
            _: &mut dyn FnMut(f64),
        ) -> Result<Vec<Turn>> {
            Fake::default().turns(&[], None, &mut |_| {})
        }

        fn prints(&mut self, _: &[f32], _: &[Turn]) -> Result<Vec<VoicePrint>> {
            anyhow::bail!("no prints")
        }
    }

    #[test]
    fn a_transcript_survives_failing_to_make_voice_prints() {
        let room = temp_dir();
        speech(&room.join(MIC_FILE));
        let processed = process_meeting(
            &room,
            &mut FailingPrints,
            &mut |_| Ok("x".into()),
            &mut |_| {},
            &KEY,
            Options {
                want_voices: true,
                ..Options::default()
            },
        )
        .unwrap();
        assert!(!processed.utterances.is_empty());
        assert!(processed.voices.is_empty());
    }

    #[test]
    fn voice_prints_are_only_made_when_asked_for_and_include_you_on_a_call() {
        let call = temp_dir();
        speech(&call.join(MIC_FILE));
        speech(&call.join(SYSTEM_FILE));
        assert!(voices_of(&call, false).is_empty());
        assert_eq!(voices_of(&call, true), ["1", "2", ME]);

        // What only echoes the call isn't your voice.
        assert_eq!(voices_with(&call, true, true), ["1", "2"]);

        // Alone on a call, with only your microphone making a sound, you're a numbered speaker.

        let room = temp_dir();
        speech(&room.join(MIC_FILE));
        assert_eq!(voices_of(&room, true), ["1", "2"]);
    }

    #[test]
    fn a_voice_print_only_hears_real_speech_and_says_who_has_none() {
        let room = temp_dir();
        speech(&room.join(MIC_FILE));
        // The first speaker says something, and the second only a filler.
        let mut said = 0;
        let voices = process_meeting(
            &room,
            &mut WithPrints,
            &mut |_| {
                said += 1;
                Ok(if said == 1 { "eins zwei drei" } else { "ja" }.to_string())
            },
            &mut |_| {},
            &KEY,
            Options {
                want_voices: true,
                ..Options::default()
            },
        )
        .unwrap()
        .voices;
        assert_eq!(voices.len(), 2);
        assert_eq!((voices[0].speaker.as_str(), voices[0].seconds), ("1", 1.0));
        assert_eq!((voices[1].speaker.as_str(), voices[1].seconds), ("2", 0.0));
        assert!(voices[1].print.is_empty());
    }

    /// What a transcript written whole and then given to speakers says, and how many stretches were
    /// written.
    fn by_phrases(dir: &Path, answer: &[(f64, f64, &str)]) -> (Vec<(String, String)>, usize) {
        let mut asked = 0;
        let mut write = |_: Vec<f32>| -> Result<Vec<Phrase>> {
            asked += 1;
            Ok(answer
                .iter()
                .map(|&(start, end, text)| Phrase {
                    start,
                    end,
                    text: text.to_string(),
                })
                .collect())
        };
        let said = process_meeting_with(
            dir,
            &mut Fake::default(),
            Transcriber::Phrases(&mut write),
            &mut |_| {},
            &KEY,
            Options::default(),
        )
        .unwrap()
        .utterances
        .into_iter()
        .map(|u| (u.speaker, u.text))
        .collect();
        (said, asked)
    }

    #[test]
    fn written_first_a_stretch_across_speakers_is_written_once_and_shared_out_by_time() {
        let room = temp_dir();
        speech(&room.join(MIC_FILE));
        // The two turns, at 0 to 1 s and 2 to 3 s, are one stretch.
        let (said, asked) = by_phrases(
            &room,
            &[(0.1, 0.9, "Hallo zusammen"), (2.1, 2.9, "Guten Tag")],
        );
        assert_eq!(asked, 1);
        assert_eq!(said, pairs(&[("1", "Hallo zusammen"), ("2", "Guten Tag")]));
    }

    #[test]
    fn written_first_a_phrase_both_speakers_share_is_nobodys() {
        let room = temp_dir();
        speech(&room.join(MIC_FILE));
        let (said, _) = by_phrases(&room, &[(0.0, 3.0, "alles in einem Satz")]);
        assert_eq!(said, pairs(&[(UNASSIGNED, "alles in einem Satz")]));
    }

    #[test]
    fn the_mic_is_you_on_a_call() {
        let dir = temp_dir();
        speech(&dir.join(MIC_FILE));
        speech(&dir.join(SYSTEM_FILE));
        let result = run(
            &dir,
            &mut Fake::default(),
            &["mein Beitrag", "noch etwas", "Hallo zusammen", "Guten Tag"],
            None,
        );
        assert_eq!(
            result,
            pairs(&[
                (ME, "mein Beitrag"),
                ("1", "Hallo zusammen"),
                (ME, "noch etwas"),
                ("2", "Guten Tag")
            ])
        );
    }

    #[test]
    fn without_system_audio_the_mic_is_separated() {
        let dir = temp_dir();
        speech(&dir.join(MIC_FILE));
        assert_eq!(
            run(&dir, &mut Fake::default(), &["eins", "zwei"], None),
            pairs(&[("1", "eins"), ("2", "zwei")])
        );
    }

    #[test]
    fn you_are_counted_separately_on_a_call() {
        let dir = temp_dir();
        speech(&dir.join(MIC_FILE));
        speech(&dir.join(SYSTEM_FILE));
        let mut fake = Fake::default();
        run(&dir, &mut fake, &[], Some(3));
        assert_eq!(fake.counts, [Some(2), Some(1)]);
    }

    #[test]
    fn one_track_uses_the_full_count() {
        let dir = temp_dir();
        speech(&dir.join(SYSTEM_FILE));
        let mut fake = Fake::default();
        run(&dir, &mut fake, &[], Some(2));
        assert_eq!(fake.counts, [Some(2)]);
    }
}
