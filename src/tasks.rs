//! The tasks a meeting's summary names, read from the summary that's already there. Nothing here asks
//! a model anything, or sends anything anywhere.

use crate::difflib;
use crate::store::Task;
use crate::summary::{UNVERIFIED, is_note, numbers_in};
use regex::{Regex, RegexBuilder};
use std::sync::OnceLock;

/// The summary's heading for its list of tasks.
const HEADING: &str = "Aufgaben";
/// Longer than this before a colon is a sentence, not someone's name.
const MAX_NAME_CHARS: usize = 40;
const MAX_NAME_WORDS: usize = 4;
/// A model words a task differently each time, so two lines are one task if they share this much of
/// the shorter one's words, or are this alike letter by letter. Letters alone can't go lower, as
/// "Angebot prüfen" and "Angebot schicken" are different tasks with a lot of letters in common.
const SAME_WORDS: f64 = 0.6;
const SAME_LETTERS: f64 = 0.85;
/// Words shorter than this say little about a task, like "die" or "an".
const MIN_WORD_CHARS: usize = 4;
/// Words sharing this many first letters count as one, as with "schicken" and "schickt".
const WORD_STEM_CHARS: usize = 6;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParsedTask {
    pub who: String,
    pub what: String,
    pub due: String,
}

/// What the task list shows. By default, what's still open, of anyone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TaskFilter {
    pub show_done: bool,
    /// Only this person's tasks, or with an empty name, only tasks with nobody named.
    pub person: Option<String>,
    pub search: String,
}

impl TaskFilter {
    /// Whether a task shows. `words` are what's searched for, in lower case, each of which can be
    /// anywhere in what the row shows.
    fn shows(&self, task: &Task, words: &[String]) -> bool {
        if task.done && !self.show_done {
            return false;
        }
        if let Some(person) = &self.person
            && person.to_lowercase() != task.who.to_lowercase()
        {
            return false;
        }
        let title = task
            .meeting
            .as_ref()
            .map_or("", |(_, title)| title.as_str());
        let row = [task.who.as_str(), &task.what, &task.due, title]
            .join("\n")
            .to_lowercase();
        words.iter().all(|word| row.contains(word))
    }
}

/// The tasks this filter shows, in the order they came.
pub fn visible_tasks(tasks: &[Task], filter: &TaskFilter) -> Vec<Task> {
    let search = filter.search.to_lowercase();
    let words: Vec<String> = search.split_whitespace().map(str::to_string).collect();
    tasks
        .iter()
        .filter(|task| filter.shows(task, &words))
        .cloned()
        .collect()
}

/// A meeting's tasks in the list, or with no meeting, those added by hand.
#[derive(Clone, Debug, PartialEq)]
pub struct TaskGroup {
    pub meeting: Option<(i64, String)>,
    pub tasks: Vec<Task>,
}

/// Tasks under their meetings. Meetings stay in the order their first task came, and tasks in the order
/// they came within a meeting, so a meeting with something open comes before one with everything done.
/// Those added by hand come last.
pub fn group_by_meeting(tasks: Vec<Task>) -> Vec<TaskGroup> {
    let mut groups: Vec<TaskGroup> = Vec::new();
    let mut by_hand: Vec<Task> = Vec::new();
    for task in tasks {
        let Some((id, _)) = &task.meeting else {
            by_hand.push(task);
            continue;
        };
        let known = groups
            .iter_mut()
            .find(|group| group.meeting.as_ref().is_some_and(|(known, _)| known == id));
        match known {
            Some(group) => group.tasks.push(task),
            None => groups.push(TaskGroup {
                meeting: task.meeting.clone(),
                tasks: vec![task],
            }),
        }
    }
    if !by_hand.is_empty() {
        groups.push(TaskGroup {
            meeting: None,
            tasks: by_hand,
        });
    }
    groups
}

/// Everyone named on tasks that are shown when done ones are or aren't, each once, by name. Whether
/// someone is listed doesn't depend on who's currently chosen or searched for.
pub fn people_on_tasks(tasks: &[Task], show_done: bool) -> Vec<String> {
    let mut people: Vec<String> = Vec::new();
    for task in tasks.iter().filter(|task| show_done || !task.done) {
        let known = people
            .iter()
            .any(|person| person.to_lowercase() == task.who.to_lowercase());
        if !task.who.is_empty() && !known {
            people.push(task.who.clone());
        }
    }
    people.sort_by_key(|person| person.to_lowercase());
    people
}

/// Tasks as text to paste elsewhere. Meeting titles stay out, as they aren't part of the task and may
/// say more than the person pasting this means to share.
pub fn tasks_as_text(tasks: &[Task]) -> String {
    let lines: Vec<String> = tasks
        .iter()
        .map(|task| {
            let mut line = String::from(if task.done { "- [x] " } else { "- [ ] " });
            if !task.who.is_empty() {
                line.push_str(&task.who);
                line.push_str(": ");
            }
            line.push_str(&task.what);
            if !task.due.is_empty() {
                line.push_str(", ");
                line.push_str(&task.due);
            }
            line
        })
        .collect();
    lines.join("\n")
}

/// The lines of a summary's list of tasks, each once.
pub fn task_lines(summary: &str) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut inside = false;
    for raw in summary.lines() {
        let line = raw.trim();
        if let Some(heading) = line.strip_prefix('#') {
            inside = heading
                .trim_start_matches('#')
                .trim()
                .eq_ignore_ascii_case(HEADING);
            continue;
        }
        let Some(item) = line.strip_prefix(['-', '*']).filter(|_| inside) else {
            continue;
        };
        let item = item.trim();
        let same = |known: &String| known.to_lowercase() == item.to_lowercase();
        if is_note(item) && !lines.iter().any(same) {
            lines.push(item.to_string());
        }
    }
    lines
}

fn looks_like_a_name(text: &str) -> bool {
    let name = text.trim();
    !name.is_empty()
        && name.chars().count() <= MAX_NAME_CHARS
        && name.split_whitespace().count() <= MAX_NAME_WORDS
        && !["bis ", "spätestens "]
            .iter()
            .any(|word| name.to_lowercase().starts_with(word))
}

/// A deadline after the text, as in "Unterlagen, bis Freitag" or "Hosting, spätestens am Mittwoch",
/// with the word it starts with. Without the comma, "von Montag bis Freitag prüfen" isn't one.
fn split_due(text: &str) -> (&str, &str) {
    static AFTER_COMMA: OnceLock<Regex> = OnceLock::new();
    static AFTER_SPACE: OnceLock<Regex> = OnceLock::new();
    let after_comma = AFTER_COMMA.get_or_init(|| {
        RegexBuilder::new(r"^(.*\S)\s*,\s*((?:bis|spätestens)\s+\S.*)$")
            .case_insensitive(true)
            .build()
            .expect("valid")
    });
    let after_space = AFTER_SPACE.get_or_init(|| {
        RegexBuilder::new(r"^(.*\S)\s+((?:bis|spätestens)\s+\S.*)$")
            .case_insensitive(true)
            .build()
            .expect("valid")
    });
    let found = after_comma.captures(text).or_else(|| {
        let has_a_start = text.to_lowercase().contains("von ");
        after_space.captures(text).filter(|_| !has_a_start)
    });
    match found {
        // "bis wann" repeats the instruction the model was given, and says nothing.
        Some(parts) if !parts[2].to_lowercase().starts_with("bis wann") => (
            parts.get(1).map_or("", |m| m.as_str()),
            parts.get(2).map_or("", |m| m.as_str()),
        ),
        _ => (text, ""),
    }
}

/// Split a line such as "Mira: Unterlagen, bis Freitag". A part that isn't there stays empty, and
/// whatever can't be told apart stays in `what`, so nothing gets lost.
pub fn parse_task(line: &str) -> ParsedTask {
    let line = line.trim();
    let (line, flag) = match line.strip_suffix(UNVERIFIED) {
        Some(rest) => (rest.trim_end(), UNVERIFIED),
        None => (line, ""),
    };
    let (who, rest) = match line.split_once(':') {
        // A space after it, or it's a time such as 14:00 or a web address.
        Some((name, rest)) if looks_like_a_name(name) && rest.starts_with(' ') => {
            (name.trim(), rest.trim())
        }
        _ => ("", line),
    };
    // Speech that couldn't be told to be anyone's isn't someone to hand a task to.
    let who = if who.eq_ignore_ascii_case("nicht zugeordnet") {
        ""
    } else {
        who
    };
    let (what, due) = split_due(rest);
    let due = due.trim().trim_end_matches('.');
    // The warning about a number stays with the part that holds it, or at least stays visible.
    let what = what.trim().trim_end_matches('.');
    let (what, due) = if due.is_empty() {
        (format!("{what}{flag}"), String::new())
    } else {
        (what.to_string(), format!("{due}{flag}"))
    };
    ParsedTask {
        who: who.to_string(),
        what,
        due,
    }
}

fn word_stems(text: &str) -> Vec<String> {
    let mut stems: Vec<String> = text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| word.chars().count() >= MIN_WORD_CHARS)
        .map(|word| word.chars().take(WORD_STEM_CHARS).collect())
        .collect();
    stems.sort_unstable();
    stems.dedup();
    stems
}

/// Whether this is a numbered speaker, who may turn out to be anyone with a name. Older summaries call
/// them Speaker.
fn is_unnamed(who: &str) -> bool {
    who.is_empty()
        || ["Sprecher ", "Speaker "].iter().any(|word| {
            who.strip_prefix(word)
                .is_some_and(|number| number.chars().all(|c| c.is_ascii_digit()))
        })
}

/// A person's name for comparing, with what older summaries call you.
fn person(who: &str) -> String {
    let who = who.to_lowercase();
    if who == "you" { "ich".to_string() } else { who }
}

/// How close two lines from summaries are as one task, above 0 if they are one at all. Different
/// people or different numbers are different tasks however alike the rest reads. A deadline isn't
/// compared, as it can come and go between summaries of the same task.
fn likeness(first: &str, second: &str) -> f64 {
    let (first, second) = (parse_task(first), parse_task(second));
    let same_person = is_unnamed(&first.who)
        || is_unnamed(&second.who)
        || person(&first.who) == person(&second.who);
    if !same_person || numbers_in(&first.what) != numbers_in(&second.what) {
        return 0.0;
    }
    // The warning about a number is the same words on any task it's on.
    let text = |task: &ParsedTask| task.what.trim_end_matches(UNVERIFIED).to_lowercase();
    let (a, b) = (text(&first), text(&second));
    let letters = difflib::ratio(
        &a.chars().collect::<Vec<_>>(),
        &b.chars().collect::<Vec<_>>(),
    );
    let (a, b) = (word_stems(&a), word_stems(&b));
    let shared = a.iter().filter(|stem| b.contains(stem)).count();
    let words = shared as f64 / a.len().min(b.len()).max(1) as f64;
    if words >= SAME_WORDS || letters >= SAME_LETTERS {
        // Closest first by letters, as a short task can share all its words with several longer ones.
        letters
    } else {
        0.0
    }
}

/// Which lines of a new summary are which lines of an earlier one, as (earlier, new) positions. Each
/// line is used once, best match first.
pub fn match_tasks(earlier: &[String], new: &[String]) -> Vec<(usize, usize)> {
    let mut candidates: Vec<(f64, usize, usize)> = Vec::new();
    for (i, first) in earlier.iter().enumerate() {
        for (j, second) in new.iter().enumerate() {
            let score = likeness(first, second);
            if score > 0.0 {
                candidates.push((score, i, j));
            }
        }
    }
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut pairs: Vec<(usize, usize)> = Vec::new();
    for (_, i, j) in candidates {
        if !pairs.iter().any(|(a, b)| *a == i || *b == j) {
            pairs.push((i, j));
        }
    }
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unassigned_speech_is_nobody_to_hand_a_task_to() {
        let task = parse_task("Nicht zugeordnet: Raum buchen, bis Freitag");
        assert_eq!(task.who, "");
        assert_eq!(task.what, "Raum buchen");
        assert_eq!(task.due, "bis Freitag");
    }
    use crate::summary::{Notes, compose_summary};

    fn task(who: &str, what: &str, due: &str) -> ParsedTask {
        ParsedTask {
            who: who.to_string(),
            what: what.to_string(),
            due: due.to_string(),
        }
    }

    fn listed(what: &str, done: bool) -> Task {
        Task {
            id: 0,
            meeting: None,
            who: String::new(),
            what: what.to_string(),
            due: String::new(),
            done,
        }
    }

    fn lines(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|text| text.to_string()).collect()
    }

    #[test]
    fn the_same_task_in_other_words_is_recognized() {
        for (first, second) in [
            ("Mira: Unterlagen schicken", "Mira: Schickt die Unterlagen"),
            ("Mira: Unterlagen, bis Freitag", "mira: Unterlagen"),
            ("Mira: Unterlagen", "Unterlagen"),
            ("Tobias: Angebot", "Tobias: Angebot prüfen"),
            // After processing a meeting again, names are numbers until they're given again.
            ("Mira: Unterlagen", "Sprecher 2: Unterlagen"),
            ("Mira: Unterlagen", "Speaker 2: Unterlagen"),
            ("You: Unterlagen", "Ich: Unterlagen"),
        ] {
            assert_eq!(
                match_tasks(&lines(&[first]), &lines(&[second])),
                [(0, 0)],
                "{first} / {second}"
            );
        }
    }

    #[test]
    fn different_tasks_stay_different() {
        for (first, second) in [
            ("Mira: Unterlagen", "Tobias: Unterlagen"),
            ("Mira: Angebot prüfen", "Mira: Angebot schicken"),
            (
                "Mira: 40 Exemplare bestellen",
                "Mira: 80 Exemplare bestellen",
            ),
            ("Mira: Raum buchen", "Mira: Rechnung bezahlen"),
            ("Mira: Unterlagen prüfen", "Mira: Unterschrift prüfen"),
            ("Speaker 1: Raum buchen", "Speaker 1: Rechnung bezahlen"),
        ] {
            assert!(
                match_tasks(&lines(&[first]), &lines(&[second])).is_empty(),
                "{first} / {second}"
            );
        }
    }

    #[test]
    fn the_warning_about_a_number_doesnt_make_tasks_alike() {
        let flagged = |text: &str| format!("{text}{UNVERIFIED}");
        assert!(
            match_tasks(
                &[flagged("Mira: Raum 12 buchen")],
                &[flagged("Mira: Rechnung 12 zahlen")]
            )
            .is_empty()
        );
        assert_eq!(
            match_tasks(
                &[flagged("Mira: Raum 12 buchen")],
                &lines(&["Mira: Raum 12 buchen"])
            ),
            [(0, 0)]
        );
    }

    #[test]
    fn each_line_is_used_once_and_the_closest_wins() {
        let earlier = lines(&["Mira: Angebot", "Mira: Angebot prüfen"]);
        let new = lines(&["Mira: Angebot prüfen"]);
        assert_eq!(match_tasks(&earlier, &new), [(1, 0)]);
        assert_eq!(
            match_tasks(
                &lines(&["Tobias: Liste"]),
                &lines(&["Mira: Unterlagen", "Tobias: Liste", "Tobias: Liste holen"])
            ),
            [(0, 1)]
        );
    }

    fn from_meeting(who: &str, what: &str, due: &str, title: &str) -> Task {
        Task {
            meeting: Some((1, title.to_string())),
            who: who.to_string(),
            due: due.to_string(),
            ..listed(what, false)
        }
    }

    fn what_shows(tasks: &[Task], filter: &TaskFilter) -> Vec<String> {
        visible_tasks(tasks, filter)
            .into_iter()
            .map(|task| task.what)
            .collect()
    }

    #[test]
    fn tasks_are_grouped_under_their_meetings_with_those_added_by_hand_last() {
        let in_meeting = |id: i64, what: &str, done: bool| Task {
            meeting: Some((id, format!("Runde {id}"))),
            ..listed(what, done)
        };
        // As the list comes from the database: what's open first, across meetings.
        let groups = group_by_meeting(vec![
            listed("von Hand", false),
            in_meeting(2, "zwei offen", false),
            in_meeting(1, "eins offen", false),
            in_meeting(3, "drei erledigt", true),
            in_meeting(2, "zwei erledigt", true),
        ]);
        let shape: Vec<(Option<i64>, Vec<&str>)> = groups
            .iter()
            .map(|group| {
                (
                    group.meeting.as_ref().map(|(id, _)| *id),
                    group.tasks.iter().map(|task| task.what.as_str()).collect(),
                )
            })
            .collect();
        assert_eq!(
            shape,
            [
                (Some(2), vec!["zwei offen", "zwei erledigt"]),
                (Some(1), vec!["eins offen"]),
                (Some(3), vec!["drei erledigt"]),
                (None, vec!["von Hand"]),
            ]
        );
        assert!(group_by_meeting(Vec::new()).is_empty());
    }

    #[test]
    fn two_meetings_with_one_title_stay_apart() {
        let same = |id: i64, what: &str| Task {
            meeting: Some((id, "Jour fixe".to_string())),
            ..listed(what, false)
        };
        assert_eq!(group_by_meeting(vec![same(1, "a"), same(2, "b")]).len(), 2);
    }

    #[test]
    fn the_list_can_be_filtered_by_person() {
        let tasks = [
            from_meeting("Mira", "Angebot", "", "Runde"),
            from_meeting("mira", "Liste", "", "Runde"),
            from_meeting("Tobias", "Raum", "", "Runde"),
            from_meeting("", "Ohne Namen", "", "Runde"),
        ];
        let by = |person: &str| TaskFilter {
            person: Some(person.to_string()),
            ..TaskFilter::default()
        };
        assert_eq!(what_shows(&tasks, &by("MIRA")), ["Angebot", "Liste"]);
        assert_eq!(what_shows(&tasks, &by("")), ["Ohne Namen"]);
        assert_eq!(what_shows(&tasks, &TaskFilter::default()).len(), 4);
    }

    #[test]
    fn a_search_looks_through_all_that_a_row_shows() {
        let tasks = [
            from_meeting("Mira", "Angebot", "bis Freitag", "Runde"),
            from_meeting("Tobias", "Raum", "", "Planung"),
            listed("Einkauf für BÜRO", false),
        ];
        let find = |search: &str| TaskFilter {
            search: search.to_string(),
            ..TaskFilter::default()
        };
        for (search, found) in [
            ("mira", "Angebot"),
            ("ANGEB", "Angebot"),
            ("freitag", "Angebot"),
            (" planung ", "Raum"),
            ("büro", "Einkauf für BÜRO"),
            // Words from different parts of the row, in any order.
            ("mira angebot", "Angebot"),
            ("freitag MIRA runde", "Angebot"),
        ] {
            assert_eq!(what_shows(&tasks, &find(search)), [found], "{search}");
        }
        assert!(what_shows(&tasks, &find("nichts davon")).is_empty());
        assert!(what_shows(&tasks, &find("mira raum")).is_empty());
        assert_eq!(what_shows(&tasks, &find("  ")).len(), 3);
    }

    #[test]
    fn filters_work_together() {
        let mut done = from_meeting("Mira", "Angebot erledigt", "", "Runde");
        done.done = true;
        let tasks = [
            from_meeting("Mira", "Angebot offen", "", "Runde"),
            from_meeting("Mira", "Liste", "", "Runde"),
            from_meeting("Tobias", "Angebot", "", "Runde"),
            done,
        ];
        let mut filter = TaskFilter {
            person: Some("Mira".to_string()),
            search: "angebot".to_string(),
            ..TaskFilter::default()
        };
        assert_eq!(what_shows(&tasks, &filter), ["Angebot offen"]);
        filter.show_done = true;
        assert_eq!(
            what_shows(&tasks, &filter),
            ["Angebot offen", "Angebot erledigt"]
        );
    }

    #[test]
    fn everyone_on_a_task_can_be_chosen_once() {
        let mut done = from_meeting("Clara", "Fertig", "", "Runde");
        done.done = true;
        let tasks = [
            from_meeting("Tobias", "Raum", "", "Runde"),
            from_meeting("mira", "Liste", "", "Runde"),
            from_meeting("Mira", "Angebot", "", "Runde"),
            from_meeting("", "Ohne Namen", "", "Runde"),
            done,
        ];
        assert_eq!(people_on_tasks(&tasks, false), ["mira", "Tobias"]);
        assert_eq!(people_on_tasks(&tasks, true), ["Clara", "mira", "Tobias"]);
    }

    #[test]
    fn tasks_become_text_without_their_meetings_title() {
        let mut done = from_meeting("Tobias", "Raum", "", "Geheime Runde");
        done.done = true;
        let tasks = [
            from_meeting("Mira", "Angebot", "bis Freitag", "Geheime Runde"),
            done,
            listed("Liste", false),
        ];
        assert_eq!(
            tasks_as_text(&tasks),
            "- [ ] Mira: Angebot, bis Freitag\n- [x] Tobias: Raum\n- [ ] Liste"
        );
    }

    #[test]
    fn done_tasks_only_show_when_asked_for() {
        let tasks = [listed("offen", false), listed("erledigt", true)];
        let what = |filter: &TaskFilter| -> Vec<String> {
            visible_tasks(&tasks, filter)
                .into_iter()
                .map(|task| task.what)
                .collect()
        };
        assert_eq!(what(&TaskFilter::default()), ["offen"]);
        assert_eq!(
            what(&TaskFilter {
                show_done: true,
                ..TaskFilter::default()
            }),
            ["offen", "erledigt"]
        );
    }

    #[test]
    fn a_task_is_split_into_who_what_and_when() {
        assert_eq!(
            parse_task("Mira: Unterlagen, bis Freitag"),
            task("Mira", "Unterlagen", "bis Freitag")
        );
        assert_eq!(
            parse_task("Speaker 2: Dokumentieren, bis zum 15.07.2024."),
            task("Speaker 2", "Dokumentieren", "bis zum 15.07.2024")
        );
        assert_eq!(
            parse_task("Tobias: Angebot schicken bis Freitag"),
            task("Tobias", "Angebot schicken", "bis Freitag")
        );
        // As the real model wrote it.
        assert_eq!(
            parse_task(
                "Speaker 3: Hosting-Übergabe organisieren, spätestens am nächsten Mittwoch."
            ),
            task(
                "Speaker 3",
                "Hosting-Übergabe organisieren",
                "spätestens am nächsten Mittwoch"
            )
        );
    }

    #[test]
    fn what_isnt_said_stays_empty() {
        assert_eq!(
            parse_task("Mira: Unterlagen"),
            task("Mira", "Unterlagen", "")
        );
        assert_eq!(
            parse_task("Unterlagen schicken, bis Freitag"),
            task("", "Unterlagen schicken", "bis Freitag")
        );
        assert_eq!(parse_task("Mira: Unterlagen, bis wann"), {
            task("Mira", "Unterlagen, bis wann", "")
        });
    }

    #[test]
    fn what_only_looks_like_a_name_or_a_deadline_stays_in_the_text() {
        // A whole sentence before the colon.
        let sentence = "Das Team klärt bis zum nächsten Termin intern: wer übernimmt";
        assert_eq!(parse_task(sentence).who, "");
        // A deadline before the colon.
        assert_eq!(parse_task("Bis Freitag: Angebot").who, "");
        assert_eq!(parse_task("Spätestens Freitag: Angebot").who, "");
        // A time and a web address.
        assert_eq!(
            parse_task("Um 14:00 Uhr Angebot schicken"),
            task("", "Um 14:00 Uhr Angebot schicken", "")
        );
        assert_eq!(parse_task("Mira: siehe https://example.org").who, "Mira");
        assert_eq!(parse_task("https://example.org lesen").who, "");
        // Nothing after the colon.
        assert_eq!(parse_task("Mira: ").what, "Mira:");
        // A span of days, not a deadline.
        assert_eq!(
            parse_task("Mira: von Montag bis Freitag prüfen"),
            task("Mira", "von Montag bis Freitag prüfen", "")
        );
    }

    #[test]
    fn the_warning_about_a_number_stays_visible() {
        let line = format!("Mira: Unterlagen, bis 3. Februar{UNVERIFIED}");
        assert_eq!(
            parse_task(&line),
            task("Mira", "Unterlagen", &format!("bis 3. Februar{UNVERIFIED}"))
        );
        let line = format!("Mira: 80 Exemplare{UNVERIFIED}");
        assert_eq!(
            parse_task(&line),
            task("Mira", &format!("80 Exemplare{UNVERIFIED}"), "")
        );
    }

    #[test]
    fn only_the_list_of_tasks_is_read_from_a_summary() {
        let summary = compose_summary(
            "Das Angebot wurde besprochen.",
            &Notes {
                topics: vec!["Angebot".to_string()],
                decisions: vec!["Mira: entscheidet über alles".to_string()],
                tasks: vec![
                    "Mira: Unterlagen, bis Freitag".to_string(),
                    "Tobias: Angebot".to_string(),
                ],
                open: vec!["Wer: testet die Schnittstelle?".to_string()],
            },
        );
        assert_eq!(
            task_lines(&summary),
            ["Mira: Unterlagen, bis Freitag", "Tobias: Angebot"]
        );
    }

    #[test]
    fn nothing_to_do_is_no_task_and_a_repeat_is_one() {
        let empty = compose_summary("Kurz.", &Notes::default());
        assert!(task_lines(&empty).is_empty());
        assert!(task_lines("Nur Text ohne Überschrift\n- Mira: Unterlagen").is_empty());
        assert_eq!(
            task_lines("## Aufgaben\n- Mira: PRÜFEN\n- mira: prüfen\n* Tobias: Liste"),
            ["Mira: PRÜFEN", "Tobias: Liste"]
        );
    }
}
