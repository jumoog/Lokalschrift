//! Summaries from Claude, through Claude Code's `claude -p` and the user's own account.
//!
//! Unlike everything else in Lokalschrift, this sends text off the machine: the transcript and speaker names
//! go to Anthropic. It only runs if the user has turned it on in Settings.
//!
//! A transcript is untrusted text, because anyone in a meeting can say anything. So Claude gets no
//! tools here and can only answer, and it starts in an empty folder with the user's customizations
//! off, so nothing of theirs can act on what was said. The session isn't saved either, since Claude
//! Code would keep the transcript in plain text on disk.

use crate::summary::{self, Generated};
use anyhow::{Context, Result, bail};
use std::ffi::{OsStr, OsString};
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

const PROGRAMS: [&str; 2] = ["claude.exe", "claude.cmd"];
/// Keeps a window from flashing up, as Lokalschrift itself has no console.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Claude reads far more at once than the local model, so most meetings are one section. This errs
/// well below its limit, as the estimate of tokens is only rough.
const MAX_PROMPT_TOKENS: usize = 200_000;
const TIME_LIMIT: Duration = Duration::from_secs(15 * 60);

/// The prompt goes in through stdin, so the transcript is never on a command line, where any program
/// on this computer could read it.
const ARGUMENTS: [&str; 14] = [
    "-p",
    // No tools, so nothing said in a meeting can make it run or read anything.
    "--tools",
    "",
    "--safe-mode",
    "--strict-mcp-config",
    "--disable-slash-commands",
    "--no-session-persistence",
    "--output-format",
    "json",
    "--model",
    "opus",
    "--effort",
    "high",
    "--setting-sources=",
];

/// Claude Code has no incognito mode to turn on, so every call leaves out whatever it can: telemetry,
/// error reports and any other traffic it doesn't need to answer.
const QUIET: [(&str, &str); 3] = [
    ("DISABLE_TELEMETRY", "1"),
    ("DISABLE_ERROR_REPORTING", "1"),
    ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
];

/// Where Claude Code is, from the folders in `path` and the folder its own installer uses.
fn find_in(path: Option<&OsStr>, home: Option<&OsStr>) -> Option<PathBuf> {
    let mut folders: Vec<PathBuf> = path
        .map(|p| std::env::split_paths(p).collect())
        .unwrap_or_default();
    if let Some(home) = home {
        folders.push(Path::new(home).join(".local").join("bin"));
    }
    // A relative or empty entry means the current folder, where anyone could have left a file.
    folders
        .iter()
        .filter(|f| f.is_absolute())
        .find_map(|folder| {
            PROGRAMS
                .iter()
                .map(|program| folder.join(program))
                .find(|file| file.is_file())
        })
}

/// `path` without Lokalschrift's own library folder, which Claude Code has no use for.
fn path_without(path: &OsStr, folder: Option<&Path>) -> Option<OsString> {
    std::env::join_paths(
        std::env::split_paths(path).filter(|entry| Some(entry.as_path()) != folder),
    )
    .ok()
}

/// What Claude Code printed: the answer, or what went wrong.
fn parse_reply(output: &[u8], status: ExitStatus) -> Result<String> {
    let reply: serde_json::Value = match serde_json::from_slice(output) {
        Ok(reply) => reply,
        // What it printed to its other output isn't shown, as it could quote the transcript.
        Err(_) if !status.success() => bail!(
            "Claude Code wurde mit einem Fehler beendet ({status}). Starte claude in einem Terminal, um zu sehen, ob es läuft und angemeldet ist."
        ),
        Err(_) => {
            bail!("Claude Code hat eine Antwort gegeben, die Lokalschrift nicht lesen konnte")
        }
    };
    let text = reply.get("result").and_then(|r| r.as_str()).unwrap_or("");
    if reply
        .get("is_error")
        .and_then(|e| e.as_bool())
        .unwrap_or(true)
    {
        // Such as not being signed in.
        bail!(
            "Claude Code meldet ein Problem: {}",
            summary::brief_error(text)
        );
    }
    Ok(text.to_string())
}

fn ask(program: &Path, library_folder: Option<&Path>, prompt: &str) -> Result<String> {
    // Its own folder for each call, as another call removing a shared one would leave this one without.
    static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let folder =
        std::env::temp_dir().join(format!("lokalschrift-claude-{}-{call}", std::process::id()));
    std::fs::create_dir_all(&folder)?;
    let result = run(program, &folder, library_folder, prompt);
    let _ = std::fs::remove_dir_all(&folder);
    let (output, status) = result?;
    parse_reply(&output, status)
}

fn run(
    program: &Path,
    folder: &Path,
    library_folder: Option<&Path>,
    prompt: &str,
) -> Result<(Vec<u8>, ExitStatus)> {
    let mut command = Command::new(program);
    command
        .args(ARGUMENTS)
        .envs(QUIET)
        // Set if Lokalschrift itself was started from inside Claude Code. This is a call of its own.
        .env_remove("CLAUDECODE")
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    if let Some(path) = std::env::var_os("PATH").and_then(|p| path_without(&p, library_folder)) {
        command.env("PATH", path);
    }
    let mut child = command
        .spawn()
        .context("Claude Code konnte nicht gestartet werden")?;
    let mut input = child
        .stdin
        .take()
        .context("Die Verbindung zu Claude Code ist fehlgeschlagen")?;
    let mut output = child
        .stdout
        .take()
        .context("Die Verbindung zu Claude Code ist fehlgeschlagen")?;
    let prompt = prompt.to_string();
    // On threads of their own, since a long transcript fills the pipe before Claude Code answers.
    let writer = std::thread::spawn(move || input.write_all(prompt.as_bytes()));
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        output.read_to_end(&mut bytes).map(|_| bytes)
    });
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() > TIME_LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            bail!("Claude Code hat zu lange für die Antwort gebraucht");
        }
        std::thread::sleep(Duration::from_millis(200));
    };
    let _ = writer.join();
    let output = reader
        .join()
        .map_err(|_| anyhow::anyhow!("Die Antwort von Claude Code konnte nicht gelesen werden"))?
        .context("Die Antwort von Claude Code konnte nicht gelesen werden")?;
    Ok((output, status))
}

/// Summarize a transcript with Claude. `library_folder` is taken back out of the program's PATH.
pub fn summarize(
    lines: &[String],
    library_folder: Option<&Path>,
    on_progress: &mut dyn FnMut(&str),
) -> Result<String> {
    let path = std::env::var_os("PATH");
    let home = std::env::var_os("USERPROFILE");
    let program = find_in(path.as_deref(), home.as_deref()).context(
        "Claude Code wurde nicht gefunden. Installiere es und melde dich an, oder wähle in den Einstellungen „Auf diesem Computer“.",
    )?;
    on_progress("Claude wird gefragt…");
    let mut generate = |prompt: &str, _max: usize| {
        // No token count, as nothing here cuts Claude's answers off short.
        ask(&program, library_folder, prompt).map(|text| Generated { text, tokens: 0 })
    };
    summary::summarize_lines(
        lines,
        &mut generate,
        &summary::estimate_tokens,
        on_progress,
        MAX_PROMPT_TOKENS,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::temp_dir;

    fn exit(code: u32) -> ExitStatus {
        use std::os::windows::process::ExitStatusExt;
        ExitStatus::from_raw(code)
    }

    #[test]
    fn an_answer_is_read_and_a_problem_is_reported() {
        let good = br#"{"type":"result","is_error":false,"result":"Gr\u00fc\u00dfe"}"#;
        assert_eq!(parse_reply(good, exit(0)).unwrap(), "Grüße");
        let bad = br#"{"type":"result","is_error":true,"result":"Please run /login"}"#;
        let reported = parse_reply(bad, exit(1)).unwrap_err().to_string();
        assert!(reported.contains("/login"), "{reported}");
        assert!(parse_reply(br#"{"result":"no verdict"}"#, exit(0)).is_err());
    }

    #[test]
    fn a_crash_is_told_apart_from_an_unreadable_answer() {
        let crashed = parse_reply(b"", exit(3)).unwrap_err().to_string();
        assert!(crashed.contains("Terminal"), "{crashed}");
        let garbled = parse_reply(b"not json", exit(0)).unwrap_err().to_string();
        assert!(garbled.contains("nicht lesen"), "{garbled}");
    }

    /// A stand-in for an npm install of Claude Code, recording how it was called.
    fn fake_claude(dir: &Path, last_line: &str) -> PathBuf {
        let file = dir.join("claude.cmd");
        let record = dir.display();
        let script = format!(
            "@echo off\r\nfindstr \"^\" > \"{record}\\stdin.txt\"\r\necho %* > \"{record}\\arguments.txt\"\r\necho %CD%> \"{record}\\folder.txt\"\r\n{last_line}\r\n"
        );
        std::fs::write(&file, script).unwrap();
        file
    }

    #[test]
    fn the_transcript_goes_through_stdin_and_only_there() {
        let dir = temp_dir();
        let program = fake_claude(&dir, r#"echo {"is_error":false,"result":"fertig"}"#);
        let secret = "GEHEIM-Transkript\r\n".repeat(100_000);
        assert_eq!(ask(&program, None, &secret).unwrap(), "fertig");

        let received = std::fs::read_to_string(dir.join("stdin.txt")).unwrap();
        assert_eq!(received.len(), secret.len());
        let arguments = std::fs::read_to_string(dir.join("arguments.txt")).unwrap();
        assert!(!arguments.contains("GEHEIM"));
        assert!(arguments.contains("--tools \"\""), "{arguments}");
        assert!(
            arguments.contains("--no-session-persistence"),
            "{arguments}"
        );

        // An empty folder of its own, gone afterwards.
        let folder = std::fs::read_to_string(dir.join("folder.txt")).unwrap();
        assert!(folder.contains("lokalschrift-claude-"), "{folder}");
        assert!(!Path::new(folder.trim()).exists());
    }

    #[test]
    fn a_failing_program_is_reported() {
        let dir = temp_dir();
        let program = fake_claude(&dir, "exit /b 3");
        let error = ask(&program, None, "Text").unwrap_err().to_string();
        assert!(error.contains("Terminal"), "{error}");
    }

    #[test]
    fn a_program_in_a_relative_folder_is_never_used() {
        let name = format!("lokalschrift-relative-test-{}", std::process::id());
        std::fs::create_dir_all(&name).unwrap();
        std::fs::write(Path::new(&name).join("claude.exe"), b"").unwrap();
        let found = find_in(Some(OsStr::new(&name)), None);
        let current = find_in(Some(OsStr::new("")), None);
        std::fs::remove_dir_all(&name).unwrap();
        assert_eq!(found, None);
        assert_eq!(current, None);
    }

    #[test]
    fn claude_gets_no_tools_and_nothing_is_kept() {
        let tools = ARGUMENTS.iter().position(|a| *a == "--tools").unwrap();
        assert_eq!(ARGUMENTS[tools + 1], "");
        for needed in [
            "-p",
            "--no-session-persistence",
            "--safe-mode",
            "--strict-mcp-config",
            "--disable-slash-commands",
        ] {
            assert!(ARGUMENTS.contains(&needed), "{needed}");
        }
    }

    #[test]
    fn claude_code_is_found_on_the_path_or_where_it_installs_itself() {
        let path = temp_dir();
        let home = temp_dir();
        assert_eq!(
            find_in(Some(path.as_os_str()), Some(home.as_os_str())),
            None
        );

        let installed = home.join(".local").join("bin");
        std::fs::create_dir_all(&installed).unwrap();
        std::fs::write(installed.join("claude.exe"), b"").unwrap();
        assert_eq!(
            find_in(Some(path.as_os_str()), Some(home.as_os_str())),
            Some(installed.join("claude.exe"))
        );

        std::fs::write(path.join("claude.cmd"), b"").unwrap();
        assert_eq!(
            find_in(Some(path.as_os_str()), Some(home.as_os_str())),
            Some(path.join("claude.cmd"))
        );
        assert_eq!(find_in(None, None), None);
    }

    #[test]
    fn lokalschrifts_library_folder_stays_out_of_its_path() {
        let joined = std::env::join_paths([r"C:\a", r"C:\Lokalschrift\runtime", r"C:\b"]).unwrap();
        let cleaned = path_without(&joined, Some(Path::new(r"C:\Lokalschrift\runtime"))).unwrap();
        let entries: Vec<PathBuf> = std::env::split_paths(&cleaned).collect();
        assert_eq!(entries, [PathBuf::from(r"C:\a"), PathBuf::from(r"C:\b")]);
    }

    #[test]
    fn a_long_meeting_fits_one_prompt_unless_its_huge() {
        // A meeting of about two hours is well under this, even by an estimate that errs high.
        let two_hours = "Das ist ein ganz normaler Satz in einer langen Besprechung. ".repeat(8000);
        assert!(summary::estimate_tokens(&two_hours) < MAX_PROMPT_TOKENS);
    }
}
