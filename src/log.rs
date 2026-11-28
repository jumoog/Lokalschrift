//! The log file. It isn't encrypted, so it must never hold transcripts, file names or the user name.

use regex::RegexBuilder;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_BYTES: u64 = 1_000_000;

static LOG: Mutex<Option<PathBuf>> = Mutex::new(None);

pub fn init(data_dir: &Path) {
    *LOG.lock().unwrap_or_else(|e| e.into_inner()) = Some(data_dir.join("lokalschrift.log"));
    std::panic::set_hook(Box::new(|info| {
        // Only where it happened: a panic's message can hold file names.
        let place = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        error(&format!("unexpected error at {place}"));
    }));
}

/// Replace the Windows home folder in any casing and with either kind of separator.
pub fn redact(text: &str, home: Option<&str>) -> String {
    let Some(home) = home.filter(|h| !h.is_empty()) else {
        return text.to_string();
    };
    let parts: Vec<String> = home
        .split(['\\', '/'])
        .filter(|p| !p.is_empty())
        .map(regex::escape)
        .collect();
    match RegexBuilder::new(&parts.join(r"[\\/]+"))
        .case_insensitive(true)
        .build()
    {
        Ok(pattern) => pattern.replace_all(text, "~").into_owned(),
        Err(_) => text.to_string(),
    }
}

fn timestamp() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    format!(
        "day {days} {:02}:{:02}:{:02} UTC",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}

fn write(level: &str, message: &str) {
    let guard = LOG.lock().unwrap_or_else(|e| e.into_inner());
    let Some(path) = guard.as_ref() else { return };
    if fs::metadata(path)
        .map(|m| m.len() > MAX_BYTES)
        .unwrap_or(false)
    {
        let _ = fs::rename(path, path.with_extension("log.1"));
    }
    let home = std::env::var("USERPROFILE").ok();
    let line = redact(message, home.as_deref());
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(file, "{} {level} {line}", timestamp());
    }
}

pub fn info(message: &str) {
    write("INFO", message);
}

pub fn warn(message: &str) {
    write("WARNING", message);
}

pub fn error(message: &str) {
    write("ERROR", message);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hides_the_home_folder_in_any_form() {
        let home = Some(r"C:\Users\Someone");
        for text in [
            r"open C:\Users\Someone\a",
            r"open c:\users\SOMEONE\a",
            "open C:/Users/Someone/a",
            r"open C:\\Users\\Someone\\a",
        ] {
            let redacted = redact(text, home);
            assert!(!redacted.to_lowercase().contains("someone"), "{redacted}");
            assert!(redacted.contains('~'));
        }
    }
}
