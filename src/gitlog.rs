//! What git was asked and what it answered: each git process DoGit starts,
//! kept in memory (the newest `KEPT`) for the Git commands window. No UI
//! code here: `run_git` and the remote commands record into it, and
//! `gitlog_view.rs` draws it.

use std::collections::VecDeque;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// So many commands are kept; the older ones go.
pub const KEPT: usize = 300;

/// Of each command's output, so many bytes of stdout and of stderr are kept.
const OUTPUT: usize = 16 * 1024;

#[derive(Clone, Debug)]
pub struct Command {
    pub id: u64,
    /// The repository's folder name.
    pub repo: String,
    /// As it could be typed after `git`.
    pub line: String,
    pub started: Instant,
    /// `None` while it runs.
    pub took: Option<Duration>,
    /// Its exit status was 0; `false` also when it could not start.
    pub ok: bool,
    /// What it printed, stdout then stderr, cut to `OUTPUT` bytes each.
    pub output: String,
}

impl Command {
    /// It only reads: status, logs, diffs and the like, which run often.
    pub fn reads(&self) -> bool {
        reads(&self.line)
    }
}

struct Log {
    commands: VecDeque<Command>,
    next: u64,
}

static LOG: Mutex<Log> = Mutex::new(Log { commands: VecDeque::new(), next: 0 });

/// Changes with every command started or finished: the window redraws then.
static VERSION: AtomicU64 = AtomicU64::new(0);

pub fn version() -> u64 {
    VERSION.load(Ordering::Relaxed)
}

/// The commands, newest first.
pub fn commands() -> Vec<Command> {
    LOG.lock().map(|log| log.commands.iter().rev().cloned().collect()).unwrap_or_default()
}

pub fn clear() {
    if let Ok(mut log) = LOG.lock() {
        log.commands.clear();
    }
    VERSION.fetch_add(1, Ordering::Relaxed);
}

/// A command starts; its id is for `finished`.
pub fn started(repo: &Path, args: &[&str]) -> u64 {
    let repo = repo.file_name().map_or_else(|| repo.display().to_string(), |name| name.to_string_lossy().into_owned());
    let Ok(mut log) = LOG.lock() else { return 0 };
    let id = log.next;
    log.next += 1;
    log.commands.push_back(Command { id, repo, line: command_line(args), started: Instant::now(), took: None, ok: false, output: String::new() });
    while log.commands.len() > KEPT {
        log.commands.pop_front();
    }
    drop(log);
    VERSION.fetch_add(1, Ordering::Relaxed);
    id
}

/// The command `id` ended, having printed this.
pub fn finished(id: u64, ok: bool, stdout: &[u8], stderr: &[u8]) {
    if let Ok(mut log) = LOG.lock()
        && let Some(command) = log.commands.iter_mut().rev().find(|command| command.id == id)
    {
        command.took = Some(command.started.elapsed());
        command.ok = ok;
        command.output = [cut(stdout), cut(stderr)].into_iter().filter(|text| !text.trim().is_empty()).collect::<Vec<_>>().join("\n");
    }
    VERSION.fetch_add(1, Ordering::Relaxed);
}

/// Text of at most `OUTPUT` bytes, saying how much more there was.
fn cut(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes).replace('\0', "␀");
    let text = text.trim_end();
    if text.len() <= OUTPUT {
        return text.to_string();
    }
    let mut end = OUTPUT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n… {} more bytes", &text[..end], text.len() - end)
}

/// The arguments as they could be typed, quoting those with spaces.
fn command_line(args: &[&str]) -> String {
    let quote = |a: &&str| if a.is_empty() || a.contains([' ', '"', '\'', '\n']) { format!("{a:?}") } else { a.to_string() };
    args.iter().map(quote).collect::<Vec<_>>().join(" ")
}

/// Whether a command line only reads. The first word decides, but for the
/// commands that read or write by their arguments.
fn reads(line: &str) -> bool {
    const READS: &[&str] = &[
        "status", "log", "rev-list", "rev-parse", "for-each-ref", "show", "diff", "blame", "merge-base", "ls-files", "ls-tree", "cat-file",
        "check-ignore", "shortlog", "describe", "format-patch", "grep", "symbolic-ref", "show-ref", "name-rev", "var", "version", "difftool",
    ];
    let mut words = line.split(' ');
    let mut first = words.next().unwrap_or_default();
    // `-c key=value` before the command (auto-fetch's) says nothing of it.
    while first == "-c" {
        words.next();
        first = words.next().unwrap_or_default();
    }
    let rest: Vec<&str> = words.collect();
    match first {
        _ if READS.contains(&first) => true,
        // `config key` and `config --get…` read; `config key value` writes.
        "config" => rest.len() <= 1 || rest.iter().any(|word| word.starts_with("--get") || *word == "--list" || *word == "-l"),
        "worktree" | "stash" => rest.first().is_some_and(|word| ["list", "show"].contains(word)),
        "remote" => rest.is_empty() || rest.first().is_some_and(|word| ["-v", "get-url", "show"].contains(word)),
        "branch" | "tag" => rest.iter().any(|word| ["--show-current", "--list", "-l", "--contains", "--merged", "--points-at"].contains(word)),
        _ => false,
    }
}

/// How long ago, in a few characters: "now", "12 s", "3 min", "2 h".
pub fn ago(when: Instant) -> String {
    match when.elapsed().as_secs() {
        0..=1 => "now".into(),
        s @ 2..=59 => format!("{s} s ago"),
        s @ 60..=3599 => format!("{} min ago", s / 60),
        s => format!("{} h ago", s / 3600),
    }
}

/// How long it took: "40 ms", "1.2 s".
pub fn took(duration: Duration) -> String {
    match duration.as_millis() {
        ms @ 0..=999 => format!("{ms} ms"),
        ms => format!("{:.1} s", ms as f64 / 1000.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::tests_support::temp_repo;

    #[test]
    fn tells_reads_from_changes() {
        for line in ["status --porcelain=v2", "config user.email", "config --get-regexp x", "worktree list --porcelain", "stash list", "branch --show-current", "remote -v", "-c a=b status"] {
            assert!(reads(line), "{line}");
        }
        for line in ["commit -q -F -", "config commit.template x", "fetch --all", "worktree add -- f b", "stash push", "branch -d x", "tag v1", "remote add o u", "bisect good", "-c credential.interactive=never fetch --no-prune"] {
            assert!(!reads(line), "{line}");
        }
    }

    #[test]
    fn keeps_what_git_was_asked_and_answered() {
        let (_tmp, repo) = temp_repo();
        let before = version();
        // Through run_git, as every command goes.
        crate::worktree::run_git(&repo, &["config", "dogit.test", "with space"], None).unwrap();
        assert!(crate::worktree::run_git(&repo, &["rev-parse", "--verify", "nothing-here"], None).is_err());
        assert!(version() > before);
        let commands = commands();
        // Tests run side by side: find these two by what they ran.
        let set = commands.iter().find(|c| c.line == "config dogit.test \"with space\"").expect("the config command");
        assert!(set.ok && set.took.is_some() && !set.reads());
        let failed = commands.iter().find(|c| c.line == "rev-parse --verify nothing-here").expect("the failed command");
        assert!(!failed.ok && failed.reads());
        assert!(failed.output.contains("fatal"), "git's answer: {}", failed.output);
    }

    #[test]
    fn cuts_long_output() {
        let long = "x".repeat(OUTPUT + 10);
        assert!(cut(long.as_bytes()).ends_with("… 10 more bytes"));
        assert_eq!(took(Duration::from_millis(1234)), "1.2 s");
    }
}
