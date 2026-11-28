//! The task list: tasks read from each meeting's summary, kept in step when it's summarized
//! again or a speaker is named, and tasks added by hand.

use super::*;

/// Set once the summaries from before there was a task list have been read.
pub(super) const OLD_SUMMARIES_READ_SETTING: &str = "tasks_from_old_summaries";

/// Something someone has to do.
#[derive(Clone, Debug, PartialEq)]
pub struct Task {
    pub id: i64,
    /// The meeting it came from, with its title. None if it was added by hand.
    pub meeting: Option<(i64, String)>,
    pub who: String,
    pub what: String,
    pub due: String,
    pub done: bool,
}

/// Bring a meeting's tasks in line with its summary. A task it names again stays one task, keeps its
/// tick, and keeps what the user changed, and a deleted one stays deleted. Otherwise it takes the
/// summary's wording. A task it no longer names goes, unless the user has ticked or changed it.
pub(super) fn read_tasks(db: &Connection, id: i64, summary: &str) -> Result<()> {
    let lines = task_lines(summary);
    let known: Vec<(i64, String, bool)> = db
        .prepare(
            "SELECT id, source, done = 1 OR edited = 1 OR deleted = 1 FROM tasks
             WHERE meeting_id = ?1 AND source IS NOT NULL ORDER BY id",
        )?
        .query_map([id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let sources: Vec<String> = known.iter().map(|(_, source, _)| source.clone()).collect();
    let pairs = match_tasks(&sources, &lines);
    for (position, (task, _, touched)) in known.iter().enumerate() {
        match pairs.iter().find(|(earlier, _)| *earlier == position) {
            Some((_, new)) => {
                let line = &lines[*new];
                let parsed = parse_task(line);
                db.execute(
                    "UPDATE tasks SET source = ?1,
                     who = CASE WHEN edited = 1 OR deleted = 1 THEN who ELSE ?2 END,
                     what = CASE WHEN edited = 1 OR deleted = 1 THEN what ELSE ?3 END,
                     due = CASE WHEN edited = 1 OR deleted = 1 THEN due ELSE ?4 END
                     WHERE id = ?5",
                    params![line, parsed.who, parsed.what, parsed.due, task],
                )?;
            }
            None if !touched => {
                db.execute("DELETE FROM tasks WHERE id = ?1", [task])?;
            }
            None => {}
        }
    }
    for (position, line) in lines.iter().enumerate() {
        if !pairs.iter().any(|(_, new)| *new == position) {
            let task = parse_task(line);
            db.execute(
                "INSERT INTO tasks (meeting_id, who, what, due, source, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![id, task.who, task.what, task.due, line, now()],
            )?;
        }
    }
    Ok(())
}

/// A speaker got a name, so their tasks say that name, as the next summary will. Otherwise that
/// summary would see a different person, and the same task twice.
pub(super) fn rename_in_tasks(db: &Connection, id: i64, old: &[String], new: &str) -> Result<()> {
    let tasks: Vec<(i64, String)> = db
        .prepare("SELECT id, source FROM tasks WHERE meeting_id = ?1 AND source IS NOT NULL")?
        .query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    for (task, source) in tasks {
        let who = parse_task(&source).who.to_lowercase();
        if !old.iter().any(|name| name.to_lowercase() == who) {
            continue;
        }
        let Some((_, rest)) = source.split_once(':') else {
            continue;
        };
        db.execute(
            "UPDATE tasks SET source = ?1,
             who = CASE WHEN edited = 1 OR deleted = 1 THEN who ELSE ?2 END
             WHERE id = ?3",
            params![format!("{new}:{rest}"), new, task],
        )?;
    }
    Ok(())
}

impl Store {
    /// Meetings summarized before there was a task list get their tasks from what's already there,
    /// once, without asking any model.
    pub(super) fn read_tasks_from_old_summaries(&self) -> Result<()> {
        if self.setting(OLD_SUMMARIES_READ_SETTING, "0")? == "1" {
            return Ok(());
        }
        let summaries: Vec<(i64, String)> = self
            .db
            .prepare("SELECT meeting_id, text FROM summaries")?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let transaction = self.db.unchecked_transaction()?;
        for (id, summary) in summaries {
            read_tasks(&transaction, id, &summary)?;
        }
        transaction.commit()?;
        self.set_setting(OLD_SUMMARIES_READ_SETTING, "1")
    }

    /// Add a task by hand. It belongs to no meeting, so it stays whatever happens to meetings.
    pub fn add_task(&self, who: &str, what: &str, due: &str) -> Result<i64> {
        self.db.execute(
            "INSERT INTO tasks (who, what, due, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![who, what, due, now()],
        )?;
        Ok(self.db.last_insert_rowid())
    }

    pub fn set_task_done(&self, id: i64, done: bool) -> Result<()> {
        self.db.execute(
            "UPDATE tasks SET done = ?1 WHERE id = ?2 AND deleted = 0",
            params![done as i64, id],
        )?;
        Ok(())
    }

    /// Change a task. What's changed here is the user's own and outranks the summary from now on.
    pub fn update_task(&self, id: i64, who: &str, what: &str, due: &str) -> Result<()> {
        self.db.execute(
            "UPDATE tasks SET who = ?1, what = ?2, due = ?3, edited = 1 WHERE id = ?4 AND deleted = 0",
            params![who, what, due, id],
        )?;
        Ok(())
    }

    /// Delete a task. One from a summary leaves only the line it came from, a mark so that summarizing
    /// the meeting again doesn't bring it back. That line is also still in the summary itself.
    pub fn delete_task(&self, id: i64) -> Result<()> {
        let transaction = self.db.unchecked_transaction()?;
        transaction.execute("DELETE FROM tasks WHERE id = ?1 AND source IS NULL", [id])?;
        transaction.execute(
            "UPDATE tasks SET deleted = 1, who = '', what = '', due = '' WHERE id = ?1",
            [id],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Everything on the task list, what's still open first, then the newest meeting first.
    pub fn tasks(&self) -> Result<Vec<Task>> {
        let mut statement = self.db.prepare(
            "SELECT t.id, m.id, m.title, t.who, t.what, t.due, t.done FROM tasks t
             LEFT JOIN meetings m ON m.id = t.meeting_id
             WHERE t.deleted = 0
             ORDER BY t.done, COALESCE(m.started_at, t.created_at) DESC, t.id",
        )?;
        let rows = statement.query_map([], |row| {
            let meeting: Option<i64> = row.get(1)?;
            let title: Option<String> = row.get(2)?;
            Ok(Task {
                id: row.get(0)?,
                meeting: meeting.map(|id| (id, title.unwrap_or_default())),
                who: row.get(3)?,
                what: row.get(4)?,
                due: row.get(5)?,
                done: row.get::<_, i64>(6)? != 0,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}
