//! Local history, meetings, personal dictionary and settings, kept in one encrypted database.

use crate::diarize::VOICE_PRINT_SECONDS;
use crate::meetings::{
    MIN_SECONDS_TO_RECOGNIZE, Utterance, VoicePrint, add_to_voice, dot, older_speaker_label,
    speaker_label, suggest_voices, unit_length,
};
use crate::models::speaker_model;
use crate::secure::{KeyUnavailable, is_plain_database, remove_plaintext};
use crate::tasks::{match_tasks, parse_task, task_lines};
use anyhow::{Result, ensure};
use regex::RegexBuilder;
use rusqlite::{Connection, OptionalExtension, params};
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

mod task_list;
#[cfg(test)]
mod tests;
mod voices;

pub use task_list::Task;
use task_list::{read_tasks, rename_in_tasks};
use voices::refresh_suggestions;
pub use voices::{
    KnownVoice, MeetingVoiceRow, NameWithoutVoice, NoSuggestion, Remembered, VoiceSuggestion,
};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS history (
    id INTEGER PRIMARY KEY,
    created_at REAL NOT NULL,
    text TEXT NOT NULL,
    audio_seconds REAL NOT NULL,
    process_seconds REAL NOT NULL,
    device TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS dictionary (
    phrase TEXT PRIMARY KEY COLLATE NOCASE,
    replacement TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS meetings (
    id INTEGER PRIMARY KEY,
    title TEXT NOT NULL,
    started_at REAL NOT NULL,
    state TEXT NOT NULL,  -- recording, queued, done, failed
    error TEXT,
    import_path TEXT,
    num_speakers INTEGER,
    audio_sealed INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS utterances (
    id INTEGER PRIMARY KEY,
    meeting_id INTEGER NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
    start REAL NOT NULL,
    end REAL NOT NULL,
    speaker TEXT NOT NULL,
    text TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS summaries (
    meeting_id INTEGER PRIMARY KEY REFERENCES meetings(id) ON DELETE CASCADE,
    text TEXT NOT NULL,
    created_at REAL NOT NULL,
    outdated INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_utterances_meeting ON utterances(meeting_id, start);
CREATE TABLE IF NOT EXISTS speaker_names (
    meeting_id INTEGER NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
    speaker TEXT NOT NULL,
    name TEXT NOT NULL,
    PRIMARY KEY (meeting_id, speaker)
);
";

/// `source` is the line a task came from in its meeting's summary, and empty for one added by hand,
/// which belongs to no meeting. A deleted task from a summary stays as a mark, so that summarizing the
/// meeting again doesn't bring it back.
const TASK_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS tasks (
    id INTEGER PRIMARY KEY,
    meeting_id INTEGER REFERENCES meetings(id) ON DELETE CASCADE,
    who TEXT NOT NULL,
    what TEXT NOT NULL,
    due TEXT NOT NULL,
    source TEXT,
    done INTEGER NOT NULL DEFAULT 0,
    edited INTEGER NOT NULL DEFAULT 0,
    deleted INTEGER NOT NULL DEFAULT 0,
    created_at REAL NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_tasks_meeting ON tasks(meeting_id);
";

const VOICE_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS known_voices (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL COLLATE NOCASE,
    model TEXT NOT NULL,
    print BLOB NOT NULL,
    seconds REAL NOT NULL,
    UNIQUE (name, model)
);
CREATE TABLE IF NOT EXISTS forgotten_names (
    name TEXT PRIMARY KEY COLLATE NOCASE
);
CREATE TABLE IF NOT EXISTS meeting_voices (
    meeting_id INTEGER NOT NULL REFERENCES meetings(id) ON DELETE CASCADE,
    speaker TEXT NOT NULL,
    model TEXT NOT NULL,
    print BLOB NOT NULL,
    seconds REAL NOT NULL,
    suggestion INTEGER REFERENCES known_voices(id) ON DELETE SET NULL,
    remembered INTEGER REFERENCES known_voices(id) ON DELETE SET NULL,
    dismissed INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (meeting_id, speaker)
);
";

const MEETING_COLUMNS: &str =
    "id, title, started_at, state, error, import_path, num_speakers, audio_sealed";

#[derive(Clone, Debug, PartialEq)]
pub struct Meeting {
    pub id: i64,
    pub title: String,
    pub started_at: f64,
    pub state: String,
    pub error: Option<String>,
    pub import_path: Option<String>,
    pub num_speakers: Option<i64>,
    pub audio_sealed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HistoryEntry {
    pub id: i64,
    pub created_at: f64,
    pub text: String,
    /// What was actually said, if `text` is a rewrite of it.
    pub original: Option<String>,
}

fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn like(search: &str) -> String {
    let escaped = search
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    format!("%{escaped}%")
}

fn read_meeting(row: &rusqlite::Row<'_>) -> rusqlite::Result<Meeting> {
    Ok(Meeting {
        id: row.get(0)?,
        title: row.get(1)?,
        started_at: row.get(2)?,
        state: row.get(3)?,
        error: row.get(4)?,
        import_path: row.get(5)?,
        num_speakers: row.get(6)?,
        audio_sealed: row.get::<_, i64>(7)? != 0,
    })
}

/// Replace whole-word phrases, ignoring case. Longer phrases win over shorter ones.
pub fn apply_dictionary(text: &str, entries: &[(String, String)]) -> String {
    if entries.is_empty() {
        return text.to_string();
    }
    let mut ordered: Vec<&(String, String)> = entries.iter().filter(|e| !e.0.is_empty()).collect();
    ordered.sort_by_key(|entry| std::cmp::Reverse(entry.0.chars().count()));
    let build = |pattern: String| RegexBuilder::new(&pattern).case_insensitive(true).build();
    let phrases: Vec<String> = ordered.iter().map(|e| regex::escape(&e.0)).collect();
    let (Ok(any), Ok(anchored)) = (
        build(phrases.join("|")),
        phrases
            .iter()
            .map(|phrase| build(format!(r"\A(?:{phrase})")))
            .collect::<Result<Vec<_>, _>>(),
    ) else {
        return text.to_string();
    };
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut output = String::with_capacity(text.len());
    let mut copied = 0;
    let mut search = 0;
    while search <= text.len() {
        let Some(found) = any.find_at(text, search) else {
            break;
        };
        let start = found.start();
        let boundary_before = !text[..start].chars().next_back().is_some_and(is_word);
        // The regex has no lookaround, and its match may be a longer phrase that runs into the next
        // word, so each phrase gets its own try here, longest first.
        let whole_word = boundary_before.then(|| {
            anchored.iter().enumerate().find_map(|(index, pattern)| {
                let end = start + pattern.find(&text[start..])?.end();
                let boundary_after = !text[end..].chars().next().is_some_and(is_word);
                boundary_after.then_some((index, end))
            })
        });
        if let Some(Some((index, end))) = whole_word {
            output.push_str(&text[copied..start]);
            output.push_str(&ordered[index].1);
            copied = end;
            search = end;
        } else {
            search = start + text[start..].chars().next().map_or(1, char::len_utf8);
        }
    }
    output.push_str(&text[copied..]);
    output
}

/// A raw key as SQLCipher takes it, `x'…'`.
fn key_literal(key: &[u8; 32]) -> String {
    let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
    format!("x'{hex}'")
}

fn apply_key(connection: &Connection, key: &[u8; 32]) -> rusqlite::Result<()> {
    connection.execute_batch(&format!("PRAGMA key = \"{}\"", key_literal(key)))
}

/// Whether a connection with its key applied can read the database, which a wrong key can't.
fn readable(connection: &Connection) -> bool {
    connection
        .query_row("SELECT count(*) FROM sqlite_master", [], |row| {
            row.get::<_, i64>(0)
        })
        .is_ok()
}

/// Complete a conversion that a crash cut short. The encrypted copy was verified before any swap.
fn finish_interrupted_conversion(path: &Path) -> Result<()> {
    let old = path.with_extension("plaintext");
    let new = path.with_extension("encrypting");
    if old.exists() {
        if !path.exists() {
            if new.exists() {
                fs::rename(&new, path)?;
            } else {
                fs::rename(&old, path)?;
                return Ok(());
            }
        }
        remove_plaintext(&old);
    }
    if new.exists() && path.exists() && !is_plain_database(path) {
        fs::remove_file(&new)?;
    }
    Ok(())
}

/// Copy a plaintext database into an encrypted one, check it, swap them, remove the plaintext.
///
/// Wiping comes last. At every step a complete copy of the data exists under a name that
/// `finish_interrupted_conversion` recognises, so a crash can't lose it.
fn encrypt_database(path: &Path, key: &[u8; 32]) -> Result<()> {
    let target = path.with_extension("encrypting");
    if target.exists() {
        fs::remove_file(&target)?;
    }
    let mut counts = Vec::new();
    {
        let plain = Connection::open(path)?;
        plain.execute(
            "ATTACH DATABASE ?1 AS encrypted KEY ?2",
            params![target.to_string_lossy(), key_literal(key)],
        )?;
        plain.query_row("SELECT sqlcipher_export('encrypted')", [], |_| Ok(()))?;
        plain.execute_batch("DETACH DATABASE encrypted")?;
        let mut statement = plain.prepare("SELECT name FROM sqlite_master WHERE type = 'table'")?;
        let tables: Vec<String> = statement
            .query_map([], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        for table in tables {
            let count: i64 =
                plain.query_row(&format!("SELECT count(*) FROM \"{table}\""), [], |row| {
                    row.get(0)
                })?;
            counts.push((table, count));
        }
    }
    {
        let check = Connection::open(&target)?;
        apply_key(&check, key)?;
        for (table, count) in &counts {
            let found: i64 =
                check.query_row(&format!("SELECT count(*) FROM \"{table}\""), [], |row| {
                    row.get(0)
                })?;
            ensure!(
                found == *count,
                "beim Verschlüsseln der Datenbank gingen Zeilen in {table} verloren"
            );
        }
    }
    let old = path.with_extension("plaintext");
    fs::rename(path, &old)?;
    fs::rename(&target, path)?;
    remove_plaintext(&old);
    for suffix in ["-journal", "-wal"] {
        let mut name = path.as_os_str().to_owned();
        name.push(suffix);
        let leftover = std::path::PathBuf::from(name);
        if leftover.exists() {
            remove_plaintext(&leftover);
        }
    }
    crate::log::info("encrypted the existing database");
    Ok(())
}

/// Open the encrypted database, creating it or converting a plaintext one as needed.
fn connect(path: &Path, key: &[u8; 32]) -> Result<Connection> {
    finish_interrupted_conversion(path)?;
    if path.exists() && is_plain_database(path) {
        encrypt_database(path, key)?;
    }
    let connection = Connection::open(path)?;
    apply_key(&connection, key)?;
    if !readable(&connection) {
        return Err(KeyUnavailable(format!(
            "{} lässt sich mit diesem Schlüssel nicht öffnen.",
            path.display()
        ))
        .into());
    }
    Ok(connection)
}

pub struct Store {
    db: Connection,
}

/// Whether the encrypted database at `path` opens with `key`, without changing it.
pub fn check_encrypted(path: &Path, key: &[u8; 32]) -> Result<()> {
    let connection = Connection::open(path)?;
    apply_key(&connection, key)?;
    ensure!(
        readable(&connection),
        "die Datenbank lässt sich mit diesem Schlüssel nicht öffnen"
    );
    Ok(())
}

impl Store {
    /// Write a consistent copy of the whole database to `target`, encrypted with `key`, while it
    /// stays in use. Nothing can change it meanwhile, as this holds the connection.
    pub fn export_encrypted(&self, target: &Path, key: &[u8; 32]) -> Result<()> {
        if target.exists() {
            fs::remove_file(target)?;
        }
        self.db.execute(
            "ATTACH DATABASE ?1 AS copy KEY ?2",
            params![target.to_string_lossy(), key_literal(key)],
        )?;
        let exported = self
            .db
            .query_row("SELECT sqlcipher_export('copy')", [], |_| Ok(()));
        self.db.execute_batch("DETACH DATABASE copy")?;
        exported?;
        Ok(())
    }

    pub fn open(path: &Path, key: &[u8; 32]) -> Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let db = connect(path, key)?;
        db.execute_batch("PRAGMA foreign_keys = ON")?;
        // What's deleted, voice prints above all, gets overwritten instead of staying in free pages.
        db.query_row("PRAGMA secure_delete = ON", [], |_| Ok(()))?;
        db.execute_batch(SCHEMA)?;
        db.execute_batch(VOICE_SCHEMA)?;
        db.execute_batch(TASK_SCHEMA)?;
        let columns: Vec<String> = db
            .prepare("PRAGMA table_info(meetings)")?
            .query_map([], |row| row.get(1))?
            .collect::<rusqlite::Result<_>>()?;
        if !columns.iter().any(|c| c == "num_speakers") {
            db.execute_batch("ALTER TABLE meetings ADD COLUMN num_speakers INTEGER")?;
        }
        let history_columns: Vec<String> = db
            .prepare("PRAGMA table_info(history)")?
            .query_map([], |row| row.get(1))?
            .collect::<rusqlite::Result<_>>()?;
        if !history_columns.iter().any(|c| c == "original") {
            db.execute_batch("ALTER TABLE history ADD COLUMN original TEXT")?;
        }
        if !columns.iter().any(|c| c == "audio_sealed") {
            db.execute_batch(
                "ALTER TABLE meetings ADD COLUMN audio_sealed INTEGER NOT NULL DEFAULT 0",
            )?;
        }
        let voice_columns: Vec<String> = db
            .prepare("PRAGMA table_info(meeting_voices)")?
            .query_map([], |row| row.get(1))?
            .collect::<rusqlite::Result<_>>()?;
        if !voice_columns.iter().any(|c| c == "dismissed") {
            db.execute_batch(
                "ALTER TABLE meeting_voices ADD COLUMN dismissed INTEGER NOT NULL DEFAULT 0",
            )?;
        }
        let store = Store { db };
        // What counts as alike can change between versions, and this is no reason not to start.
        if refresh_suggestions(&store.db).is_err() {
            crate::log::warn("couldn't work out voice suggestions");
        }
        // Only a convenience, tried again at the next start, and no reason not to start.
        if store.read_tasks_from_old_summaries().is_err() {
            crate::log::warn("couldn't read tasks from older summaries");
        }
        Ok(store)
    }

    #[cfg(test)]
    pub fn backdate_history_for_test(&self, id: i64, created_at: f64) {
        self.db
            .execute(
                "UPDATE history SET created_at = ?1 WHERE id = ?2",
                params![created_at, id],
            )
            .unwrap();
    }

    #[cfg(test)]
    pub fn drop_utterances_for_test(&self) {
        self.db.execute_batch("DROP TABLE utterances").unwrap();
    }

    pub fn add_history(
        &self,
        text: &str,
        audio_seconds: f64,
        process_seconds: f64,
        device: &str,
    ) -> Result<()> {
        self.db.execute(
            "INSERT INTO history (created_at, text, audio_seconds, process_seconds, device) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![now(), text, audio_seconds, process_seconds, device],
        )?;
        Ok(())
    }

    /// Save a rewritten dictation along with what was actually said.
    pub fn add_rewritten_history(
        &self,
        text: &str,
        original: &str,
        audio_seconds: f64,
        process_seconds: f64,
        device: &str,
    ) -> Result<()> {
        self.db.execute(
            "INSERT INTO history (created_at, text, original, audio_seconds, process_seconds, device) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![now(), text, original, audio_seconds, process_seconds, device],
        )?;
        Ok(())
    }

    pub fn history(&self, search: &str, limit: i64) -> Result<Vec<HistoryEntry>> {
        let mut statement = self.db.prepare(
            "SELECT id, created_at, text, original FROM history
             WHERE text LIKE ?1 ESCAPE '\\' OR original LIKE ?1 ESCAPE '\\'
             ORDER BY created_at DESC, id DESC LIMIT ?2",
        )?;
        let rows = statement.query_map(params![like(search), limit], |row| {
            Ok(HistoryEntry {
                id: row.get(0)?,
                created_at: row.get(1)?,
                text: row.get(2)?,
                original: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn delete_history(&self, id: i64) -> Result<()> {
        self.db.execute("DELETE FROM history WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn dictionary(&self) -> Result<Vec<(String, String)>> {
        let mut statement = self
            .db
            .prepare("SELECT phrase, replacement FROM dictionary ORDER BY phrase")?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_word(&self, phrase: &str, replacement: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO dictionary (phrase, replacement) VALUES (?1, ?2)
             ON CONFLICT(phrase) DO UPDATE SET replacement = excluded.replacement",
            params![phrase, replacement],
        )?;
        Ok(())
    }

    pub fn delete_word(&self, phrase: &str) -> Result<()> {
        self.db
            .execute("DELETE FROM dictionary WHERE phrase = ?1", [phrase])?;
        Ok(())
    }

    pub fn setting(&self, key: &str, default: &str) -> Result<String> {
        let value: Option<String> = self
            .db
            .query_row("SELECT value FROM settings WHERE key = ?1", [key], |row| {
                row.get(0)
            })
            .optional()?;
        Ok(value.unwrap_or_else(|| default.to_string()))
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    // Meetings

    /// Ids are never reused: audio folders and queued jobs refer to meetings by id, and SQLite
    /// would otherwise hand out a deleted meeting's id again.
    pub fn create_meeting(
        &self,
        title: &str,
        state: &str,
        import_path: Option<&str>,
        num_speakers: Option<i64>,
    ) -> Result<i64> {
        let newest: i64 =
            self.db
                .query_row("SELECT COALESCE(MAX(id), 0) FROM meetings", [], |row| {
                    row.get(0)
                })?;
        let last: i64 = self.setting("last_meeting_id", "0")?.parse().unwrap_or(0);
        let id = newest.max(last) + 1;
        self.set_setting("last_meeting_id", &id.to_string())?;
        self.db.execute(
            "INSERT INTO meetings (id, title, started_at, state, import_path, num_speakers) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, title, now(), state, import_path, num_speakers],
        )?;
        Ok(id)
    }

    pub fn meeting(&self, id: i64) -> Result<Option<Meeting>> {
        Ok(self
            .db
            .query_row(
                &format!("SELECT {MEETING_COLUMNS} FROM meetings WHERE id = ?1"),
                [id],
                read_meeting,
            )
            .optional()?)
    }

    pub fn meetings(&self, search: &str) -> Result<Vec<Meeting>> {
        let mut statement = self.db.prepare(&format!(
            "SELECT {MEETING_COLUMNS} FROM meetings m
             WHERE title LIKE ?1 ESCAPE '\\' OR EXISTS (
               SELECT 1 FROM utterances u WHERE u.meeting_id = m.id AND u.text LIKE ?1 ESCAPE '\\')
             OR EXISTS (SELECT 1 FROM summaries s WHERE s.meeting_id = m.id AND s.text LIKE ?1 ESCAPE '\\')
             ORDER BY started_at DESC, id DESC"
        ))?;
        let rows = statement.query_map([like(search)], read_meeting)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Meetings cut short by a crash or by quitting, oldest first.
    pub fn unfinished_meetings(&self) -> Result<Vec<Meeting>> {
        let mut statement = self.db.prepare(&format!(
            "SELECT {MEETING_COLUMNS} FROM meetings WHERE state IN ('recording', 'queued') ORDER BY started_at, id"
        ))?;
        let rows = statement.query_map([], read_meeting)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_meeting_state(&self, id: i64, state: &str, error: Option<&str>) -> Result<()> {
        self.db.execute(
            "UPDATE meetings SET state = ?1, error = ?2 WHERE id = ?3",
            params![state, error, id],
        )?;
        Ok(())
    }

    /// Set a meeting up to be processed again. Old speaker names no longer apply.
    pub fn queue_again(&mut self, id: i64, num_speakers: Option<i64>) -> Result<()> {
        let transaction = self.db.transaction()?;
        transaction.execute(
            "UPDATE meetings SET state = 'queued', error = NULL, num_speakers = ?1 WHERE id = ?2",
            params![num_speakers, id],
        )?;
        transaction.execute("DELETE FROM speaker_names WHERE meeting_id = ?1", [id])?;
        transaction.execute("DELETE FROM summaries WHERE meeting_id = ?1", [id])?;
        read_tasks(&transaction, id, "")?;
        transaction.execute("DELETE FROM meeting_voices WHERE meeting_id = ?1", [id])?;
        transaction.commit()?;
        Ok(())
    }

    /// Record that a recording closed properly, so a later cut-off in its audio is tampering.
    pub fn mark_audio_sealed(&self, id: i64) -> Result<()> {
        self.db
            .execute("UPDATE meetings SET audio_sealed = 1 WHERE id = ?1", [id])?;
        Ok(())
    }

    pub fn rename_meeting(&self, id: i64, title: &str) -> Result<()> {
        self.db.execute(
            "UPDATE meetings SET title = ?1 WHERE id = ?2",
            params![title, id],
        )?;
        Ok(())
    }

    pub fn delete_meeting(&self, id: i64) -> Result<()> {
        let transaction = self.db.unchecked_transaction()?;
        transaction.execute("DELETE FROM meetings WHERE id = ?1", [id])?;
        // A forgotten name is only kept while a meeting still has it.
        transaction.execute(
            "DELETE FROM forgotten_names WHERE name NOT IN (SELECT name FROM speaker_names)",
            [],
        )?;
        // Other meetings' suggestions may have rested on its voice prints.
        refresh_suggestions(&transaction)?;
        transaction.commit()?;
        Ok(())
    }

    /// Store the transcript and mark the meeting done, as one step.
    pub fn finish_meeting(&mut self, id: i64, utterances: &[Utterance]) -> Result<()> {
        let transaction = self.db.transaction()?;
        transaction.execute("DELETE FROM utterances WHERE meeting_id = ?1", [id])?;
        transaction.execute("DELETE FROM summaries WHERE meeting_id = ?1", [id])?;
        read_tasks(&transaction, id, "")?;
        {
            let mut insert = transaction
                .prepare("INSERT INTO utterances (meeting_id, start, end, speaker, text) VALUES (?1, ?2, ?3, ?4, ?5)")?;
            for u in utterances {
                insert.execute(params![id, u.start, u.end, u.speaker, u.text])?;
            }
        }
        transaction.execute(
            "UPDATE meetings SET state = 'done', error = NULL WHERE id = ?1",
            [id],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Correct a word everywhere in a meeting's transcript, as whole words, ignoring case. Returns how
    /// many parts changed. A summary written from the old text is marked as out of date.
    pub fn correct_word(&mut self, id: i64, word: &str, replacement: &str) -> Result<usize> {
        let entry = [(word.to_string(), replacement.to_string())];
        let transaction = self.db.transaction()?;
        let parts: Vec<(i64, String)> = transaction
            .prepare("SELECT id, text FROM utterances WHERE meeting_id = ?1")?
            .query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let mut changed = 0;
        for (part, text) in parts {
            let corrected = apply_dictionary(&text, &entry);
            if corrected != text {
                transaction.execute(
                    "UPDATE utterances SET text = ?1 WHERE id = ?2",
                    params![corrected, part],
                )?;
                changed += 1;
            }
        }
        if changed > 0 {
            transaction.execute(
                "UPDATE summaries SET outdated = 1 WHERE meeting_id = ?1",
                [id],
            )?;
        }
        transaction.commit()?;
        Ok(changed)
    }

    pub fn utterances(&self, id: i64) -> Result<Vec<Utterance>> {
        let mut statement =
            self.db.prepare("SELECT start, end, speaker, text FROM utterances WHERE meeting_id = ?1 ORDER BY start, id")?;
        let rows = statement.query_map([id], |row| {
            Ok(Utterance {
                start: row.get(0)?,
                end: row.get(1)?,
                speaker: row.get(2)?,
                text: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn speaker_names(&self, id: i64) -> Result<std::collections::HashMap<String, String>> {
        let mut statement = self
            .db
            .prepare("SELECT speaker, name FROM speaker_names WHERE meeting_id = ?1")?;
        let rows = statement.query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn set_speaker_name(&self, id: i64, speaker: &str, name: &str) -> Result<()> {
        ensure!(
            speaker != crate::meetings::UNASSIGNED,
            "nicht zugeordnete Sprache gehört zu niemandem"
        );
        let names = self.speaker_names(id)?;
        let mut old = vec![speaker_label(speaker, &names)];
        if !names.contains_key(speaker) {
            old.push(older_speaker_label(speaker));
        }
        let transaction = self.db.unchecked_transaction()?;
        rename_in_tasks(&transaction, id, &old, name)?;
        transaction.execute(
            "INSERT INTO speaker_names (meeting_id, speaker, name) VALUES (?1, ?2, ?3)
             ON CONFLICT(meeting_id, speaker) DO UPDATE SET name = excluded.name",
            params![id, speaker, name],
        )?;
        transaction.execute(
            "UPDATE summaries SET outdated = 1 WHERE meeting_id = ?1",
            [id],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// The stored summary and whether the transcript or speaker names changed since it was written.
    pub fn summary(&self, id: i64) -> Result<Option<(String, bool)>> {
        Ok(self
            .db
            .query_row(
                "SELECT text, outdated FROM summaries WHERE meeting_id = ?1",
                [id],
                |row| Ok((row.get(0)?, row.get::<_, i64>(1)? != 0)),
            )
            .optional()?)
    }

    /// Store a summary, and the tasks it names along with it.
    pub fn set_summary(&self, id: i64, text: &str, outdated: bool) -> Result<()> {
        let transaction = self.db.unchecked_transaction()?;
        transaction.execute(
            "INSERT INTO summaries (meeting_id, text, created_at, outdated) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(meeting_id) DO UPDATE SET
             text = excluded.text, created_at = excluded.created_at, outdated = excluded.outdated",
            params![id, text, now(), outdated as i64],
        )?;
        read_tasks(&transaction, id, text)?;
        transaction.commit()?;
        Ok(())
    }
}
