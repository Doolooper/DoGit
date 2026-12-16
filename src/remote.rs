//! Fetch, pull and push with the `git` command line, streaming git's progress
//! lines and allowing cancellation. No UI code here.

use std::io::Read as _;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
    let tree = Tree::of(&child);
    let mut stderr = child.stderr.take().expect("stderr is piped");
    let mut stdout = child.stdout.take().expect("stdout is piped");
    let child = Arc::new(Mutex::new(child));

    // Read stdout on its own thread so neither pipe can fill up and block git.
    let stdout_thread = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = stdout.read_to_end(&mut out);
        out
    });

    // Stop git when the user cancels; by force if it does not end by itself.
    let finished = Arc::new(AtomicBool::new(false));
    let watcher = {
        let child = Arc::clone(&child);
        let cancel = Arc::clone(cancel);
        let finished = Arc::clone(&finished);
        std::thread::spawn(move || {
            let mut asked = None;
            while !finished.load(Ordering::Relaxed) {
                if cancel.load(Ordering::Relaxed) {
                    let force = asked.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(2);
                    let mut child = child.lock().expect("child lock");
                    let running = matches!(child.try_wait(), Ok(None));
                    tree.stop(running, force);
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
    let messages: Vec<String> = messages.into_iter().filter(|m| parse_percent(m).is_none() && !is_statistics(m)).collect();
    if !status.success() {
        // A pull says on stdout which files conflict.
        let mut text = messages.join("\n");
        if !text.is_empty() && !stdout.trim().is_empty() {
            text.push('\n');
        }
        text.push_str(stdout.trim());
        crate::errlog::git_failed(repo, args, &text);
        bail!("git {} failed: {}", args.first().unwrap_or(&""), text);
    }
    let mut summary = messages;
    summary.extend(stdout.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string));
    Ok(summary.join("\n"))
}

/// What the server counted while it prepared the objects.
fn is_statistics(line: &str) -> bool {
    line.starts_with("remote: Enumerating objects:") || line.starts_with("remote: Total ")
}

/// A process and the ones it starts: `git pull` runs `git fetch`, which would
/// go on alone and keep our end of its output open.
#[cfg(not(windows))]
struct Tree(u32);

#[cfg(not(windows))]
impl Tree {
    fn of(child: &Child) -> Self {
        Self(child.id())
    }

    /// Git removes its lock files when it is asked to end, not when it is
    /// killed (`force`). Nothing is done once the first process is not
    /// `running`: its number may be another program's by then.
    fn stop(&self, running: bool, force: bool) {
        if !running {
            return;
        }
        let processes = Command::new("ps").args(["-A", "-o", "pid=,ppid="]).output().map(|out| out.stdout).unwrap_or_default();
        let tree = tree_of(self.0, &String::from_utf8_lossy(&processes));
        let _ = Command::new("kill").arg(if force { "-KILL" } else { "-TERM" }).args(tree.iter().map(u32::to_string)).stderr(Stdio::null()).status();
    }
}

/// On Windows a job object, which holds a process and all that it starts, and
/// ends them at once. `taskkill /T` lists them first, and a `git-upload-pack`
/// started in between stayed, with our pipe, for good. What git leaves running
/// when it is not cancelled (its maintenance) may go on.
#[cfg(windows)]
struct Tree {
    pid: u32,
    job: Option<std::os::windows::io::OwnedHandle>,
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateJobObjectW(attributes: *const std::ffi::c_void, name: *const u16) -> std::os::windows::io::RawHandle;
    fn AssignProcessToJobObject(job: std::os::windows::io::RawHandle, process: std::os::windows::io::RawHandle) -> i32;
    fn TerminateJobObject(job: std::os::windows::io::RawHandle, exit_code: u32) -> i32;
}

#[cfg(windows)]
impl Tree {
    /// To be called right after the start, before `child` has started others.
    fn of(child: &Child) -> Self {
        use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
        // SAFETY: both arguments may be null. The handle is ours alone, and not
        // null where it is taken; `child` keeps its own open.
        let job = unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            (!job.is_null()).then(|| OwnedHandle::from_raw_handle(job)).filter(|job| AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) != 0)
        };
        Self { pid: child.id(), job }
    }

    /// Windows has no way to ask a program without a window to end, so this is
    /// always by force. The job may be ended also when the first process is not
    /// `running` any more and others are.
    fn stop(&self, running: bool, _force: bool) {
        use std::os::windows::io::AsRawHandle as _;
        use std::os::windows::process::CommandExt as _;
        if let Some(job) = &self.job {
            // SAFETY: the handle is open as long as `self`.
            unsafe { TerminateJobObject(job.as_raw_handle(), 1) };
        } else if running {
            // CREATE_NO_WINDOW, as in `git_command`.
            let _ = Command::new("taskkill")
                .args(["/T", "/F", "/PID", &self.pid.to_string()])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(0x0800_0000)
                .status();
        }
    }
}

/// `root` and the processes below it, from lines of "pid parent".
#[cfg_attr(windows, allow(dead_code))]
fn tree_of(root: u32, processes: &str) -> Vec<u32> {
    let pairs: Vec<(u32, u32)> = processes
        .lines()
        .filter_map(|line| {
            let mut numbers = line.split_whitespace().map(str::parse);
            Some((numbers.next()?.ok()?, numbers.next()?.ok()?))
        })
        .collect();
    let mut tree = vec![root];
    let mut at = 0;
    while let Some(&parent) = tree.get(at) {
        for &(pid, _) in pairs.iter().filter(|&&(_, p)| p == parent) {
            if !tree.contains(&pid) {
                tree.push(pid);
            }
        }
        at += 1;
    }
    tree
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

        // A pull that conflicts names the file.
        std::fs::write(a.join("file.txt"), "a side\n").unwrap();
        worktree::stage_all(&a).unwrap();
        worktree::commit(&a, "A again").unwrap();
        let err = run(&a, &RemoteOp::Pull, &tx, &cancel).unwrap_err().to_string();
        assert!(err.contains("CONFLICT") && err.contains("file.txt") && !err.contains("Enumerating"), "{err}");

        drop(tx);
        assert!(rx.iter().count() > 0, "git printed no progress lines");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn finds_the_processes_below_one() {
        let processes = "    1     0\n   10     1\n   11    10\n   12    11\n   13     1\n   14    10\n";
        assert_eq!(tree_of(10, processes), [10, 11, 14, 12]);
        assert_eq!(tree_of(99, ""), [99]);
    }

    /// `git pull` runs `git fetch`, which must not go on alone.
    #[test]
    fn cancel_stops_what_git_started_too() {
        let (_tmp, repo) = worktree::tests_support::temp_repo();
        let git = |args: &[&str]| run_git(&repo, args, None).unwrap();
        // A server that takes the connection and never answers.
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("git://{}/r.git", server.local_addr().unwrap());
        git(&["checkout", "-q", "-B", "main"]);
        git(&["remote", "add", "origin", &url]);
        git(&["config", "branch.main.remote", "origin"]);
        git(&["config", "branch.main.merge", "refs/heads/main"]);
        let cancel = Arc::new(AtomicBool::new(false));
        let presses = Arc::clone(&cancel);
        let started = std::time::Instant::now();
        let server = std::thread::spawn(move || {
            let connection = server.accept().unwrap();
            presses.store(true, Ordering::Relaxed);
            // Hang up in the end, or a failure of this test would never end.
            std::thread::sleep(Duration::from_secs(8));
            drop(connection);
        });
        let result = run(&repo, &RemoteOp::Pull, &channel().0, &cancel);
        assert_eq!(result.unwrap_err().to_string(), "cancelled");
        assert!(started.elapsed() < Duration::from_secs(5), "still waited {:?}", started.elapsed());
        drop(server);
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
