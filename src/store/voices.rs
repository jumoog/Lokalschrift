//! Recognizing people by their voice: the prints kept with each meeting, the people remembered from
//! them, and the suggestions that come of comparing the two.

use super::*;

fn read_people(db: &Connection) -> Result<Vec<(i64, String, Vec<f32>)>> {
    let people = db
        .prepare("SELECT id, model, print FROM known_voices ORDER BY id")?
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                unit_length(&print_from_bytes(&row.get::<_, Vec<u8>>(2)?)),
            ))
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(people)
}

fn read_voice_rows(db: &Connection) -> Result<Vec<MeetingVoiceRow>> {
    let rows = db
        .prepare(
            "SELECT v.meeting_id, v.speaker, v.model, v.print, v.seconds,
                    v.suggestion IS NOT NULL, v.remembered, v.dismissed <> 0,
                    EXISTS (SELECT 1 FROM speaker_names n
                            WHERE n.meeting_id = v.meeting_id AND n.speaker = v.speaker)
             FROM meeting_voices v ORDER BY v.meeting_id, v.speaker",
        )?
        .query_map([], |row| {
            Ok(MeetingVoiceRow {
                meeting: row.get(0)?,
                speaker: row.get(1)?,
                model: row.get(2)?,
                print: print_from_bytes(&row.get::<_, Vec<u8>>(3)?),
                seconds: row.get(4)?,
                suggested: row.get(5)?,
                remembered: row.get(6)?,
                dismissed: row.get(7)?,
                named: row.get(8)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

/// Who a meeting's speakers can be compared with: each person's whole voice, and the meetings they were
/// named in, as a voice sounds most like itself on the same line and a long meeting elsewhere would
/// outweigh that in the whole. Someone named in this meeting isn't also someone else in it.
fn voice_candidates(
    people: &[(i64, String, Vec<f32>)],
    rows: &[MeetingVoiceRow],
    meeting: i64,
    model: &str,
) -> Vec<(i64, Vec<f32>)> {
    let here: Vec<i64> = rows
        .iter()
        .filter(|row| row.meeting == meeting)
        .filter_map(|row| row.remembered)
        .collect();
    let mut known: Vec<(i64, Vec<f32>)> = people
        .iter()
        .filter(|person| person.1 == model && !here.contains(&person.0))
        .map(|person| (person.0, person.2.clone()))
        .collect();
    known.extend(
        rows.iter()
            .filter(|row| row.meeting != meeting && row.model == model)
            .filter_map(|row| row.remembered.map(|person| (person, row.print.clone())))
            .filter(|(person, _)| !here.contains(person)),
    );
    known
}

/// Work out again who each unnamed speaker might be. This runs whenever a voice is added or named, as
/// meetings are often processed before anyone gets named, and what the user turned down stays turned
/// down.
pub(super) fn refresh_suggestions(db: &Connection) -> Result<()> {
    let people = read_people(db)?;
    let rows = read_voice_rows(db)?;
    let mut meetings: Vec<i64> = rows.iter().map(|row| row.meeting).collect();
    meetings.dedup();
    for meeting in meetings {
        let own: Vec<&MeetingVoiceRow> = rows.iter().filter(|row| row.meeting == meeting).collect();
        let Some(model) = own.first().map(|row| row.model.as_str()) else {
            continue;
        };
        let known = voice_candidates(&people, &rows, meeting, model);
        let voices: Vec<VoicePrint> = own
            .iter()
            .filter(|row| row.is_open())
            .map(|row| VoicePrint {
                speaker: row.speaker.clone(),
                seconds: row.seconds,
                print: row.print.clone(),
            })
            .collect();
        let suggestions = suggest_voices(&voices, &known, speaker_model(model).recognize_voice);
        for voice in &voices {
            db.execute(
                "UPDATE meeting_voices SET suggestion = ?1 WHERE meeting_id = ?2 AND speaker = ?3",
                params![suggestions.get(&voice.speaker), meeting, voice.speaker],
            )?;
        }
    }
    Ok(())
}

/// Someone whose voice Lokalschrift remembers.
#[derive(Clone, Debug, PartialEq)]
pub struct KnownVoice {
    pub id: i64,
    pub name: String,
    pub model: String,
    pub seconds: f64,
}

/// A voice print kept with a meeting.
#[derive(Clone, Debug, PartialEq)]
pub struct MeetingVoiceRow {
    pub meeting: i64,
    pub speaker: String,
    pub model: String,
    pub print: Vec<f32>,
    pub seconds: f64,
    pub suggested: bool,
    /// Who this speaker was named as, among those remembered.
    pub remembered: Option<i64>,
    pub dismissed: bool,
    pub named: bool,
}

impl MeetingVoiceRow {
    /// Whether this speaker could still be suggested as someone.
    fn is_open(&self) -> bool {
        !self.named && !self.dismissed && self.remembered.is_none()
    }
}

/// Why a meeting suggests nobody.
#[derive(Clone, Debug, PartialEq)]
pub enum NoSuggestion {
    RecognizingOff,
    /// It was processed while recognizing was off.
    NoPrints,
    /// Remembered voices were made with another way of telling voices apart.
    OtherModel,
    TooLittleSpeech,
    /// Nobody sounds alike enough. Says who came closest.
    NotAlike {
        name: String,
        alike: f32,
        needed: f32,
    },
}

/// What became of naming a speaker, for their voice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Remembered {
    Saved,
    /// The meeting has no voice print of this speaker, which is the case if it was processed while
    /// recognizing was off.
    NoPrint,
    TooLittleSpeech {
        seconds: f64,
    },
}

/// A name in a meeting that won't be suggested elsewhere, as its voice isn't remembered.
#[derive(Clone, Debug, PartialEq)]
pub struct NameWithoutVoice {
    pub name: String,
    pub meeting: String,
    /// How long they speak, if the meeting has a voice print of them at all.
    pub seconds: Option<f64>,
}

/// A speaker in a meeting who sounds like someone Lokalschrift remembers.
#[derive(Clone, Debug, PartialEq)]
pub struct VoiceSuggestion {
    pub speaker: String,
    pub name: String,
}

pub(super) fn print_to_bytes(print: &[f32]) -> Vec<u8> {
    print.iter().flat_map(|value| value.to_le_bytes()).collect()
}

fn print_from_bytes(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| f32::from_le_bytes(*chunk))
        .collect()
}

impl Store {
    /// Keep a meeting's voice prints, and note who each speaker may be. Only remembered people compared
    /// using the same model can match, as prints from different models can't be compared.
    pub fn set_meeting_voices(
        &mut self,
        id: i64,
        model: &str,
        voices: &[VoicePrint],
    ) -> Result<()> {
        let transaction = self.db.transaction()?;
        transaction.execute("DELETE FROM meeting_voices WHERE meeting_id = ?1", [id])?;
        for voice in voices {
            transaction.execute(
                "INSERT INTO meeting_voices (meeting_id, speaker, model, print, seconds)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    id,
                    voice.speaker,
                    model,
                    print_to_bytes(&voice.print),
                    voice.seconds,
                ],
            )?;
        }
        refresh_suggestions(&transaction)?;
        transaction.commit()?;
        Ok(())
    }

    /// Speakers in a meeting who sound like someone remembered, and haven't been named yet.
    pub fn voice_suggestions(&self, id: i64) -> Result<Vec<VoiceSuggestion>> {
        let mut statement = self.db.prepare(
            "SELECT v.speaker, k.name FROM meeting_voices v
             JOIN known_voices k ON k.id = v.suggestion
             WHERE v.meeting_id = ?1 AND NOT EXISTS (
               SELECT 1 FROM speaker_names n WHERE n.meeting_id = v.meeting_id
               AND (n.speaker = v.speaker OR k.name = n.name))
             ORDER BY v.speaker",
        )?;
        let rows = statement.query_map([id], |row| {
            Ok(VoiceSuggestion {
                speaker: row.get(0)?,
                name: row.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The suggestion for this speaker was wrong.
    pub fn dismiss_voice_suggestion(&self, id: i64, speaker: &str) -> Result<()> {
        self.db.execute(
            "UPDATE meeting_voices SET suggestion = NULL, dismissed = 1
             WHERE meeting_id = ?1 AND speaker = ?2",
            params![id, speaker],
        )?;
        Ok(())
    }

    /// Remember this speaker's voice under this name, adding to what's known if the name is known. A
    /// speaker can only be one person, so a corrected name also takes them out of the name before it.
    /// Does nothing for a speaker with no voice print, such as you on a call, or too little speech.
    pub fn remember_voice(&mut self, id: i64, speaker: &str, name: &str) -> Result<Remembered> {
        let transaction = self.db.transaction()?;
        let found: Option<(String, Vec<u8>, f64, Option<i64>)> = transaction
            .query_row(
                "SELECT model, print, seconds, remembered FROM meeting_voices
                 WHERE meeting_id = ?1 AND speaker = ?2",
                params![id, speaker],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        let Some((model, print, seconds, remembered)) = found else {
            return Ok(Remembered::NoPrint);
        };
        if seconds < MIN_SECONDS_TO_RECOGNIZE {
            return Ok(Remembered::TooLittleSpeech { seconds });
        }
        let print = print_from_bytes(&print);
        // A print hears at most this much of someone, however long they spoke, so that one long meeting
        // doesn't outweigh every other meeting in their voice.
        let weight = seconds.min(VOICE_PRINT_SECONDS);
        if let Some(before) = remembered {
            let (same, sum, total): (bool, Vec<u8>, f64) = transaction.query_row(
                "SELECT name = ?2, print, seconds FROM known_voices WHERE id = ?1",
                params![before, name],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
            if same {
                return Ok(Remembered::Saved);
            }
            let left = total - seconds;
            if left < 1.0 {
                transaction.execute("DELETE FROM known_voices WHERE id = ?1", [before])?;
            } else {
                let sum = add_to_voice(&print_from_bytes(&sum), &print, -weight);
                transaction.execute(
                    "UPDATE known_voices SET print = ?1, seconds = ?2 WHERE id = ?3",
                    params![print_to_bytes(&sum), left, before],
                )?;
            }
        }
        let existing: Option<(i64, Vec<u8>, f64)> = transaction
            .query_row(
                "SELECT id, print, seconds FROM known_voices WHERE name = ?1 AND model = ?2",
                params![name, model],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        let person = match existing {
            Some((person, sum, total)) => {
                let sum = add_to_voice(&print_from_bytes(&sum), &print, weight);
                transaction.execute(
                    "UPDATE known_voices SET print = ?1, seconds = ?2 WHERE id = ?3",
                    params![print_to_bytes(&sum), total + seconds, person],
                )?;
                person
            }
            None => {
                let sum = add_to_voice(&vec![0.0; print.len()], &print, weight);
                transaction.execute(
                    "INSERT INTO known_voices (name, model, print, seconds) VALUES (?1, ?2, ?3, ?4)",
                    params![name, model, print_to_bytes(&sum), seconds],
                )?;
                transaction.last_insert_rowid()
            }
        };
        transaction.execute(
            "UPDATE meeting_voices SET remembered = ?1 WHERE meeting_id = ?2 AND speaker = ?3",
            params![person, id, speaker],
        )?;
        transaction.execute("DELETE FROM forgotten_names WHERE name = ?1", [name])?;
        refresh_suggestions(&transaction)?;
        transaction.commit()?;
        Ok(Remembered::Saved)
    }

    /// Names given to speakers whose voice isn't remembered, newest meeting first, so that it can be seen
    /// why they won't be suggested.
    pub fn names_without_voice(&self) -> Result<Vec<NameWithoutVoice>> {
        let mut statement = self.db.prepare(
            "SELECT n.name, m.title, v.seconds FROM speaker_names n
             JOIN meetings m ON m.id = n.meeting_id
             LEFT JOIN meeting_voices v ON v.meeting_id = n.meeting_id AND v.speaker = n.speaker
             WHERE v.remembered IS NULL
               AND NOT EXISTS (SELECT 1 FROM known_voices k WHERE k.name = n.name)
               AND NOT EXISTS (SELECT 1 FROM forgotten_names f WHERE f.name = n.name)
             ORDER BY m.started_at DESC, m.id DESC, n.name
             LIMIT 20",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(NameWithoutVoice {
                name: row.get(0)?,
                meeting: row.get(1)?,
                seconds: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Why a finished meeting suggests nobody, though there are people to suggest and speakers without a
    /// name. Nothing if it does suggest someone, or there's nobody left to suggest.
    pub fn why_no_suggestion(&self, id: i64, recognizing: bool) -> Result<Option<NoSuggestion>> {
        let known = self.known_voices()?;
        let state: Option<String> = self
            .db
            .query_row("SELECT state FROM meetings WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()?;
        let unnamed: i64 = self.db.query_row(
            "SELECT count(DISTINCT u.speaker) FROM utterances u
             WHERE u.meeting_id = ?1 AND u.speaker != '?' AND NOT EXISTS (
               SELECT 1 FROM speaker_names n
               WHERE n.meeting_id = u.meeting_id AND n.speaker = u.speaker)",
            [id],
            |row| row.get(0),
        )?;
        if known.is_empty() || state.as_deref() != Some("done") || unnamed == 0 {
            return Ok(None);
        }
        if !recognizing {
            return Ok(Some(NoSuggestion::RecognizingOff));
        }
        let rows = read_voice_rows(&self.db)?;
        let own: Vec<&MeetingVoiceRow> = rows.iter().filter(|row| row.meeting == id).collect();
        let Some(model) = own.first().map(|row| row.model.as_str()) else {
            return Ok(Some(NoSuggestion::NoPrints));
        };
        let open: Vec<&&MeetingVoiceRow> = own.iter().filter(|row| row.is_open()).collect();
        if open.is_empty() || open.iter().any(|row| row.suggested) {
            return Ok(None);
        }
        let people = read_people(&self.db)?;
        if !people.iter().any(|person| person.1 == model) {
            return Ok(Some(NoSuggestion::OtherModel));
        }
        let long_enough: Vec<&&&MeetingVoiceRow> = open
            .iter()
            .filter(|row| row.seconds >= MIN_SECONDS_TO_RECOGNIZE)
            .collect();
        if long_enough.is_empty() {
            return Ok(Some(NoSuggestion::TooLittleSpeech));
        }
        let mut closest: Option<(f32, i64)> = None;
        for (person, print) in voice_candidates(&people, &rows, id, model) {
            for row in &long_enough {
                if print.len() == row.print.len() {
                    let alike = dot(&print, &row.print);
                    if closest.is_none_or(|(best, _)| alike > best) {
                        closest = Some((alike, person));
                    }
                }
            }
        }
        let Some((alike, person)) = closest else {
            return Ok(None);
        };
        let name = known
            .iter()
            .find(|voice| voice.id == person)
            .map_or_else(String::new, |voice| voice.name.clone());
        Ok(Some(NoSuggestion::NotAlike {
            name,
            alike,
            needed: speaker_model(model).recognize_voice,
        }))
    }

    /// Every voice print kept with a meeting, for looking into why someone wasn't recognized.
    pub fn meeting_voice_rows(&self) -> Result<Vec<MeetingVoiceRow>> {
        read_voice_rows(&self.db)
    }

    /// Remembered people's voices, as unit-length prints, by the model they were made with.
    pub fn known_prints(&self) -> Result<Vec<(i64, String, Vec<f32>)>> {
        read_people(&self.db)
    }

    /// How many speakers have been given a name, by meeting.
    pub fn named_speaker_counts(&self) -> Result<Vec<(i64, i64)>> {
        let mut statement = self.db.prepare(
            "SELECT meeting_id, count(*) FROM speaker_names GROUP BY meeting_id ORDER BY meeting_id",
        )?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn known_voices(&self) -> Result<Vec<KnownVoice>> {
        let mut statement = self
            .db
            .prepare("SELECT id, name, model, seconds FROM known_voices ORDER BY name, id")?;
        let rows = statement.query_map([], |row| {
            Ok(KnownVoice {
                id: row.get(0)?,
                name: row.get(1)?,
                model: row.get(2)?,
                seconds: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Forget someone's voice, along with the prints of the speakers who were them or were suggested to
    /// be. Speakers already named keep that name, as text in their meetings. Forgetting them was a
    /// choice, so that name no longer counts as one whose voice is missing, until it's remembered again.
    pub fn delete_known_voice(&mut self, person: i64) -> Result<()> {
        let transaction = self.db.transaction()?;
        transaction.execute(
            "INSERT OR IGNORE INTO forgotten_names (name)
             SELECT k.name FROM known_voices k
             WHERE k.id = ?1 AND k.name IN (SELECT name FROM speaker_names)",
            [person],
        )?;
        transaction.execute(
            "DELETE FROM meeting_voices WHERE remembered = ?1 OR suggestion = ?1",
            [person],
        )?;
        transaction.execute("DELETE FROM known_voices WHERE id = ?1", [person])?;
        transaction.commit()?;
        Ok(())
    }

    /// Drop the voice prints of everyone in past meetings, which only exist to be remembered later.
    /// Remembered people stay, to be deleted one by one.
    pub fn delete_meeting_voices(&self) -> Result<()> {
        self.db.execute("DELETE FROM meeting_voices", [])?;
        Ok(())
    }
}
