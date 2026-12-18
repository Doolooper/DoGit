//! The error log: failed git commands, load failures and panics, with the
//! time (UTC), appended to `dogit.log` in the settings folder (next to
//! `repos.txt`), so a problem can be reported after its message is gone.
//! Over `MAX_BYTES` the file moves to `dogit.old.log` and a new one starts.
//! Nothing is written until `init` names the folder (tests never do).

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const FILE: &str = "dogit.log";
const OLD_FILE: &str = "dogit.old.log";
const MAX_BYTES: u64 = 1_000_000;

/// The log file, once `init` has run.
static LOG: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Log to `dir` from now on, and log panics too (before the usual message).
pub fn init(dir: &Path) {
    *LOG.lock().unwrap_or_else(|e| e.into_inner()) = Some(dir.join(FILE));
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        error(&format!("panic in thread {}", thread.name().unwrap_or("unnamed")), &info.to_string());
        previous(info);
    }));
}

/// The folder the log is in, if logging is on.
pub fn folder() -> Option<PathBuf> {
    LOG.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|f| f.parent().map(Path::to_path_buf))
}

/// Record an error: `what` failed with `message`.
pub fn error(what: &str, message: &str) {
    let Some(path) = LOG.lock().unwrap_or_else(|e| e.into_inner()).clone() else {
        return;
    };
    let text = entry(now(), what, message);
    // Logging must never be the reason something else fails.
    let _ = append(&path, &text, MAX_BYTES);
}

/// The time now, in UTC: the local time zone would need jiff's zone
/// lookup, about 200 KB of binary (`gix::date::Time::now_local_or_utc`).
fn now() -> gix::date::Time {
    let seconds = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    gix::date::Time::new(seconds as i64, 0)
}

/// Record a failed git command run in `repo`.
pub fn git_failed(repo: &Path, args: &[&str], message: &str) {
    error(&format!("git {} (in {})", command_line(args), repo.display()), message);
}

/// The arguments as they could be typed, quoting those with spaces.
fn command_line(args: &[&str]) -> String {
    let quote = |a: &&str| if a.is_empty() || a.contains([' ', '"', '\'']) { format!("{a:?}") } else { a.to_string() };
    args.iter().map(quote).collect::<Vec<_>>().join(" ")
}

/// One entry: a line with the local time and what failed, then the message indented.
fn entry(time: gix::date::Time, what: &str, message: &str) -> String {
    let local = time.seconds + i64::from(time.offset);
    let sign = if time.offset < 0 { '-' } else { '+' };
    let offset = time.offset.unsigned_abs();
    let zone = if offset == 0 { "UTC".to_string() } else { format!("{sign}{:02}{:02}", offset / 3600, offset % 3600 / 60) };
    let mut text =
        format!("{}:{:02} {zone}  {what}\n", crate::git::format_time(time.seconds, time.offset), local.rem_euclid(60));
    for line in message.trim().lines() {
        text.push_str("    ");
        text.push_str(line.trim_end());
        text.push('\n');
    }
    text
}

/// Append `text` to `path`, first moving a file that would pass `max` bytes aside.
fn append(path: &Path, text: &str, max: u64) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if std::fs::metadata(path).is_ok_and(|m| m.len() + text.len() as u64 > max) {
        std::fs::rename(path, path.with_file_name(OLD_FILE))?;
    }
    let mut file = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(text.as_bytes())
}

/// One entry of the log, as `entry` wrote it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// "2026-12-14 21:30:05 UTC".
    pub time: String,
    /// What failed: "git fetch (in /r)", "panic in thread main".
    pub what: String,
    /// What it said, one line after another.
    pub message: String,
}

/// At most as many entries are shown, the newest.
pub const SHOWN: usize = 500;

/// The entries of a log's text, oldest first. A line that is not indented
/// starts one: its time, two spaces, and what failed.
pub fn parse(text: &str) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    for line in text.lines() {
        match (line.strip_prefix("    "), entries.last_mut()) {
            (Some(said), Some(last)) => {
                if !last.message.is_empty() {
                    last.message.push('\n');
                }
                last.message.push_str(said);
            }
            (Some(_), None) => {}
            (None, _) if line.trim().is_empty() => {}
            (None, _) => {
                let (time, what) = line.split_once("  ").unwrap_or(("", line));
                entries.push(Entry { time: time.to_string(), what: what.to_string(), message: String::new() });
            }
        }
    }
    entries
}

/// The newest entries of the log and the one before it, newest first; none
/// when logging is off or nothing was written yet.
pub fn read() -> std::io::Result<Vec<Entry>> {
    let Some(path) = LOG.lock().unwrap_or_else(|e| e.into_inner()).clone() else { return Ok(Vec::new()) };
    let mut text = String::new();
    for file in [path.with_file_name(OLD_FILE), path] {
        match std::fs::read(&file) {
            Ok(bytes) => text.push_str(&String::from_utf8_lossy(&bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    let mut entries = parse(&text);
    entries.reverse();
    entries.truncate(SHOWN);
    Ok(entries)
}

/// Show the log folder in Finder, Explorer or the file manager.
pub fn open_folder() -> std::io::Result<()> {
    let dir = folder().ok_or_else(|| std::io::Error::other("no settings folder"))?;
    std::fs::create_dir_all(&dir)?;
    let program = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    std::process::Command::new(program).arg(&dir).spawn().map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_have_local_time_and_indented_lines() {
        // 2026-12-14 21:30:05 at +01:30.
        let time = gix::date::Time::new(1_797_283_805 - 5400, 5400);
        let text = entry(time, "git fetch (in /r)", "fatal: no remote\nhint: add one\n");
        assert_eq!(text, "2026-12-14 21:30:05 +0130  git fetch (in /r)\n    fatal: no remote\n    hint: add one\n");
        let west = entry(gix::date::Time::new(0, -5 * 3600), "x", "");
        assert!(west.starts_with("1969-12-31 19:00:00 -0500  x\n"), "{west}");
        assert_eq!(entry(gix::date::Time::new(0, 0), "x", ""), "1970-01-01 00:00:00 UTC  x\n");
    }

    #[test]
    fn entries_are_read_back() {
        let text = format!("{}{}", entry(gix::date::Time::new(0, 0), "git fetch (in /r)", "fatal: no remote\n  hint: add one"), entry(gix::date::Time::new(60, 0), "panic in thread main", ""));
        assert_eq!(
            parse(&text),
            [
                Entry { time: "1970-01-01 00:00:00 UTC".into(), what: "git fetch (in /r)".into(), message: "fatal: no remote\n  hint: add one".into() },
                Entry { time: "1970-01-01 00:01:00 UTC".into(), what: "panic in thread main".into(), message: String::new() },
            ]
        );
        assert!(parse("    stray line\n\n").is_empty());
    }

    #[test]
    fn command_lines_quote_spaces() {
        assert_eq!(command_line(&["commit", "-m", "two words", ""]), r#"commit -m "two words" """#);
    }

    #[test]
    fn appends_then_moves_a_full_file_aside() {
        let dir = std::env::temp_dir().join(format!("dogit-errlog-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join(FILE);
        append(&path, "one\n", 10).unwrap();
        append(&path, "two\n", 10).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\ntwo\n");
        append(&path, "three\n", 10).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "three\n");
        assert_eq!(std::fs::read_to_string(dir.join(OLD_FILE)).unwrap(), "one\ntwo\n");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
