//! Fetch, pull and push with the `git` command line, streaming git's progress
//! lines and allowing cancellation. No UI code here.

use std::io::Read as _;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::worktree::{git_command, run_git};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteOp {
    /// Fetch every remote and prune deleted remote branches.
    Fetch,
    /// Pull the current branch from its upstream, as configured (merge or rebase).
    Pull,
    /// Push the current branch to its upstream.
    Push,
    /// First push of a branch: push to the default remote and set it as upstream.
    Publish,
}

impl RemoteOp {
    pub fn name(&self) -> &'static str {
        match self {
            RemoteOp::Fetch => "Fetch",
            RemoteOp::Pull => "Pull",
            RemoteOp::Push => "Push",
            RemoteOp::Publish => "Publish",
        }
    }
}

/// Run `op` in `repo`. Progress lines go to `progress` as git prints them;
/// setting `cancel` stops git. Returns git's closing messages.
pub fn run(repo: &Path, op: &RemoteOp, progress: &Sender<String>, cancel: &Arc<AtomicBool>) -> Result<String> {
    let args: Vec<String> = match op {
        RemoteOp::Fetch => vec!["fetch".into(), "--all".into(), "--prune".into(), "--progress".into()],
        RemoteOp::Pull => vec!["pull".into(), "--progress".into()],
        RemoteOp::Push => vec!["push".into(), "--progress".into()],
        RemoteOp::Publish => {
            let remote = default_remote(repo)?;
            vec!["push".into(), "--progress".into(), "--set-upstream".into(), remote, "HEAD".into()]
        }
    };
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    run_streaming(repo, &args, progress, cancel)
}

/// `origin` if it exists, otherwise the only remote.
fn default_remote(repo: &Path) -> Result<String> {
    let out = run_git(repo, &["remote"], None)?;
    let remotes: Vec<&str> = out.lines().map(str::trim).filter(|r| !r.is_empty()).collect();
    if remotes.contains(&"origin") {
        return Ok("origin".into());
    }
    match remotes.as_slice() {
        [only] => Ok(only.to_string()),
        [] => bail!("this repository has no remote to push to"),
        _ => bail!("several remotes and none is called origin; push once from a terminal to choose one"),
    }
}

/// Run git, sending each progress line (git separates them with `\r` or `\n`)
/// to `progress` and killing git if `cancel` is set.
pub fn run_streaming(repo: &Path, args: &[&str], progress: &Sender<String>, cancel: &Arc<AtomicBool>) -> Result<String> {
    let mut child = git_command(repo, args)
        .spawn()
        .context("could not start git; is it installed and on PATH?")?;
    let mut stderr = child.stderr.take().expect("stderr is piped");
    let mut stdout = child.stdout.take().expect("stdout is piped");
    let child = Arc::new(Mutex::new(child));

    // Read stdout on its own thread so neither pipe can fill up and block git.
    let stdout_thread = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = stdout.read_to_end(&mut out);
        out
    });

    // Kill git when the user cancels.
    let finished = Arc::new(AtomicBool::new(false));
    let watcher = {
        let child = Arc::clone(&child);
        let cancel = Arc::clone(cancel);
        let finished = Arc::clone(&finished);
        std::thread::spawn(move || {
            while !finished.load(Ordering::Relaxed) {
                if cancel.load(Ordering::Relaxed) {
                    let _ = child.lock().expect("child lock").kill();
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        })
    };

    // Split stderr into lines on `\r` or `\n`. Lines ended by `\n` are kept as
    // messages; `\r`-ended ones are progress updates that get overwritten.
    let mut messages: Vec<String> = Vec::new();
    let mut line = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = match stderr.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        for &byte in &buf[..n] {
            if byte == b'\r' || byte == b'\n' {
                let text = String::from_utf8_lossy(&line).trim().to_string();
                line.clear();
                if text.is_empty() {
                    continue;
                }
                let _ = progress.send(text.clone());
                if byte == b'\n' {
                    messages.push(text);
                }
            } else {
                line.push(byte);
            }
        }
    }
    let tail = String::from_utf8_lossy(&line).trim().to_string();
    if !tail.is_empty() {
        messages.push(tail);
    }

    let status = child.lock().expect("child lock").wait()?;
    finished.store(true, Ordering::Relaxed);
    let _ = watcher.join();
    let stdout = String::from_utf8_lossy(&stdout_thread.join().unwrap_or_default()).into_owned();

    if cancel.load(Ordering::Relaxed) {
        bail!("cancelled");
    }
    // Progress lines that also ended with `\n` (e.g. "Receiving objects: 100% ..., done.") are noise here.
    let messages: Vec<String> = messages.into_iter().filter(|m| parse_percent(m).is_none()).collect();
    if !status.success() {
        let text = if messages.is_empty() { stdout.trim().to_string() } else { messages.join("\n") };
        crate::errlog::git_failed(repo, args, &text);
        bail!("git {} failed: {}", args.first().unwrap_or(&""), text);
    }
    let mut summary = messages;
    summary.extend(stdout.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string));
    Ok(summary.join("\n"))
}

/// The percentage in a git progress line such as
/// `Receiving objects:  45% (123/270), 1.2 MiB | 3 MiB/s`.
pub fn parse_percent(line: &str) -> Option<f32> {
    let percent_at = line.find('%')?;
    let digits_start = line[..percent_at].rfind(|c: char| !c.is_ascii_digit()).map_or(0, |i| i + 1);
    let value: f32 = line[digits_start..percent_at].parse().ok()?;
    (0.0..=100.0).contains(&value).then_some(value / 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree;
    use std::sync::mpsc::channel;

    #[test]
    fn parses_progress_percent() {
        assert_eq!(parse_percent("Receiving objects:  45% (123/270), 1.2 MiB"), Some(0.45));
        assert_eq!(parse_percent("Counting objects: 100% (3/3), done."), Some(1.0));
        assert_eq!(parse_percent("From github.com:org/repo"), None);
    }

    /// Publish, push, fetch and pull between two clones of a local bare repository.
    #[test]
    fn publish_push_fetch_pull_round_trip() {
        let root = std::env::temp_dir().join(format!("dogit-remote-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let git = |dir: &Path, args: &[&str]| run_git(dir, args, None).unwrap();
        let setup = |dir: &Path| {
            git(dir, &["config", "user.name", "DoGit Test"]);
            git(dir, &["config", "user.email", "test@example.invalid"]);
            git(dir, &["config", "commit.gpgsign", "false"]);
            git(dir, &["config", "pull.rebase", "false"]);
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = channel();

        git(&root, &["init", "-q", "--bare", "-b", "main", "remote.git"]);
        let remote_url = root.join("remote.git").display().to_string();
        git(&root, &["clone", "-q", &remote_url, "a"]);
        let a = root.join("a");
        setup(&a);
        // An empty clone's unborn branch name follows the local default; pin it.
        git(&a, &["symbolic-ref", "HEAD", "refs/heads/main"]);
        std::fs::write(a.join("file.txt"), "one\n").unwrap();
        worktree::stage_all(&a).unwrap();
        worktree::commit(&a, "First").unwrap();

        // The branch has no upstream yet: publish sets it.
        run(&a, &RemoteOp::Publish, &tx, &cancel).unwrap();
        assert_eq!(worktree::status(&a).unwrap().upstream.as_deref(), Some("origin/main"));

        git(&root, &["clone", "-q", &remote_url, "b"]);
        let b = root.join("b");
        setup(&b);
        std::fs::write(b.join("file.txt"), "one\ntwo\n").unwrap();
        worktree::stage_all(&b).unwrap();
        worktree::commit(&b, "Second").unwrap();
        run(&b, &RemoteOp::Push, &tx, &cancel).unwrap();

        run(&a, &RemoteOp::Fetch, &tx, &cancel).unwrap();
        assert_eq!(worktree::status(&a).unwrap().behind, 1);
        run(&a, &RemoteOp::Pull, &tx, &cancel).unwrap();
        assert_eq!(worktree::status(&a).unwrap().behind, 0);
        assert_eq!(std::fs::read_to_string(a.join("file.txt")).unwrap().replace("\r\n", "\n"), "one\ntwo\n");

        // Pushing with nothing to push still succeeds.
        run(&a, &RemoteOp::Push, &tx, &cancel).unwrap();

        // A rejected push reports git's reason.
        std::fs::write(b.join("file.txt"), "b side\n").unwrap();
        worktree::stage_all(&b).unwrap();
        worktree::commit(&b, "B").unwrap();
        run(&b, &RemoteOp::Push, &tx, &cancel).unwrap();
        std::fs::write(a.join("other.txt"), "a side\n").unwrap();
        worktree::stage_all(&a).unwrap();
        worktree::commit(&a, "A").unwrap();
        let err = run(&a, &RemoteOp::Push, &tx, &cancel).unwrap_err().to_string();
        assert!(err.contains("rejected"), "{err}");

        drop(tx);
        assert!(rx.iter().count() > 0, "git printed no progress lines");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cancel_stops_git() {
        let cancel = Arc::new(AtomicBool::new(true));
        let (tx, _rx) = channel();
        // Any command will do; the watcher kills it right away.
        let result = run_streaming(&std::env::temp_dir(), &["--version"], &tx, &cancel);
        assert!(result.is_err());
    }
}
