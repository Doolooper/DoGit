//! Fetch, pull and push with the `git` command line, streaming git's progress
//! lines and allowing cancellation. No UI code here.

use std::io::Read as _;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};

use crate::fetching::{AutoFetch, Fetch};
use crate::push_to::PushTo;
use crate::worktree::{git_command, run_git};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteOp {
    /// Fetch as chosen: by default every remote, pruning deleted remote branches.
    Fetch(Fetch),
    /// The fetch that runs by itself, every few minutes; it never prunes.
    AutoFetch(AutoFetch),
    /// Pull the current branch from its upstream, as configured (merge or rebase).
    Pull,
    /// Push the current branch to its upstream.
    Push,
    /// First push of a branch: push to the default remote and set it as upstream.
    Publish,
    /// Put the branch in the place of its upstream, dropping commits there.
    ForcePush(ForcePush),
    /// Push it to a remote and a branch there that were chosen.
    PushTo(PushTo),
}

impl RemoteOp {
    pub fn name(&self) -> &'static str {
        match self {
            RemoteOp::Fetch(_) => "Fetch",
            RemoteOp::AutoFetch(_) => "Auto-fetch",
            RemoteOp::Pull => "Pull",
            RemoteOp::Push | RemoteOp::PushTo(_) => "Push",
            RemoteOp::Publish => "Publish",
            RemoteOp::ForcePush(_) => "Force push",
        }
    }
}

/// A push that drops commits of the upstream, as it is asked about: from one
/// commit to another, whatever either branch becomes in the meantime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForcePush {
    branch: String,
    /// The branch's commit, which is pushed.
    head: String,
    /// "origin/main", as it was last fetched.
    upstream: String,
    remote: String,
    /// The branch there: "refs/heads/main".
    remote_ref: String,
    /// The commit that must still be there.
    expected: String,
    /// Commits there that `head` does not have, and the other way round.
    dropped: u32,
    added: u32,
}

impl ForcePush {
    /// What a force push of `branch` would do. Git is asked where it would push
    /// to, so that nothing but the upstream is ever overwritten.
    pub fn read(repo: &Path, branch: &str) -> Result<Self> {
        let format = "--format=%(objectname)%00%(upstream)%00%(upstream:short)%00%(upstream:remotename)%00%(upstream:remoteref)%00%(push)";
        let out = run_git(repo, &["for-each-ref", format, &format!("refs/heads/{branch}")], None)?;
        let fields: Vec<&str> = out.trim_end().split('\0').collect();
        let &[head, tracking, upstream, remote, remote_ref, push] = fields.as_slice() else { bail!("there is no branch {branch}") };
        if tracking.is_empty() || remote_ref.is_empty() {
            bail!("{branch} has no upstream to push to");
        }
        if push != tracking {
            bail!("git is not set up to push {branch} to its upstream, {upstream}; force push it from a terminal");
        }
        let expected = run_git(repo, &["rev-parse", "--verify", &format!("{tracking}^{{commit}}")], None)?.trim().to_string();
        let counts = run_git(repo, &["rev-list", "--count", "--left-right", &format!("{head}...{expected}")], None)?;
        let mut counts = counts.split_whitespace().map(str::parse);
        let (Some(Ok(added)), Some(Ok(dropped))) = (counts.next(), counts.next()) else { bail!("git did not count the commits") };
        if dropped == 0 {
            bail!("{upstream} has no commit that {branch} does not have: a normal push will do");
        }
        Ok(Self {
            branch: branch.into(),
            head: head.into(),
            upstream: upstream.into(),
            remote: remote.into(),
            remote_ref: remote_ref.into(),
            expected,
            dropped,
            added,
        })
    }

    pub fn title(&self) -> String {
        format!("Force push {}?", self.branch)
    }

    /// What is asked before.
    pub fn question(&self) -> String {
        let Self { branch, upstream, remote, dropped, added, .. } = self;
        let there = self.remote_ref.strip_prefix("refs/heads/").unwrap_or(&self.remote_ref);
        let commits = |n: &u32| format!("{n} commit{}", if *n == 1 { "" } else { "s" });
        let instead = match added {
            0 => "Nothing comes in their place".into(),
            n => format!("{} of {branch} will be there instead", commits(n)),
        };
        format!("This drops {} from {there} on {remote}: what {upstream} has and {branch} does not. {instead}. If {there} has changed on {remote} since the last fetch, nothing is overwritten.", commits(dropped))
    }

    fn args(&self) -> Vec<String> {
        let Self { head, remote, remote_ref, expected, .. } = self;
        vec!["push".into(), "--progress".into(), format!("--force-with-lease={remote_ref}:{expected}"), remote.clone(), format!("{head}:{remote_ref}")]
    }
}

/// Whether git refused a normal push because the remote has commits, known
/// here, that the branch does not. (When they are not known it says "fetch
/// first".) Git does not translate these words.
pub fn needs_force(error: &str) -> bool {
    error.contains("(non-fast-forward)")
}

/// Run `op` in `repo`. Progress lines go to `progress` as git prints them;
/// setting `cancel` stops git. Returns git's closing messages.
pub fn run(repo: &Path, op: &RemoteOp, progress: &Sender<String>, cancel: &Arc<AtomicBool>) -> Result<String> {
    let args: Vec<String> = match op {
        RemoteOp::Fetch(fetch) => fetch.args(),
        RemoteOp::AutoFetch(auto) => return auto_fetch(repo, *auto, progress, cancel),
        RemoteOp::Pull => vec!["pull".into(), "--progress".into()],
        RemoteOp::Push => vec!["push".into(), "--progress".into()],
        RemoteOp::Publish => {
            let remote = default_remote(repo)?;
            vec!["push".into(), "--progress".into(), "--set-upstream".into(), remote, "HEAD".into()]
        }
        RemoteOp::ForcePush(push) => push.args(),
        RemoteOp::PushTo(push) => push.args(),
    };
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    run_streaming(repo, &args, progress, cancel).map_err(|error| match op {
        RemoteOp::ForcePush(push) if error.to_string().contains("(stale info)") => {
            anyhow!("{error}\nNothing was overwritten: {} has changed on the remote. Fetch to see what is new there.", push.upstream)
        }
        _ => error,
    })
}

/// The remote branches and tags, to tell whether a fetch brought anything.
fn remote_refs(repo: &Path) -> Result<String> {
    run_git(repo, &["for-each-ref", "--format=%(objectname) %(refname)", "refs/remotes", "refs/tags"], None)
}

/// Fetch as `auto` says; the refs it changed, one a line, or nothing when
/// nothing came: the history is not read again for nothing every few minutes.
fn auto_fetch(repo: &Path, auto: AutoFetch, progress: &Sender<String>, cancel: &Arc<AtomicBool>) -> Result<String> {
    // Nothing to fetch from: not a failure every few minutes.
    if run_git(repo, &["remote"], None)?.trim().is_empty() {
        return Ok(String::new());
    }
    let args = auto.args().ok_or_else(|| anyhow!("auto-fetch is off"))?;
    let before = remote_refs(repo)?;
    run_streaming(repo, &args.iter().map(String::as_str).collect::<Vec<_>>(), progress, cancel)?;
    let after = remote_refs(repo)?;
    let old: std::collections::HashSet<&str> = before.lines().collect();
    Ok(after.lines().filter(|line| !old.contains(line)).filter_map(|line| line.split_once(' ').map(|(_, name)| name)).collect::<Vec<_>>().join("\n"))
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
        _ => bail!("several remotes and none is called origin; choose one with Push to"),
    }
}

/// Run git, sending each progress line (git separates them with `\r` or `\n`)
/// to `progress` and killing git if `cancel` is set.
pub fn run_streaming(repo: &Path, args: &[&str], progress: &Sender<String>, cancel: &Arc<AtomicBool>) -> Result<String> {
    let logged = crate::gitlog::started(repo, args);
    let mut child = match git_command(repo, args).spawn() {
        Ok(child) => child,
        Err(error) => {
            crate::gitlog::finished(logged, false, b"", format!("could not start git: {error}").as_bytes());
            return Err(error).context("could not start git; is it installed and on PATH?");
        }
    };
    // All that git said on stderr, progress included, for the log.
    let mut said: Vec<u8> = Vec::new();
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
        said.extend_from_slice(&buf[..n]);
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
    let stdout = stdout_thread.join().unwrap_or_default();
    // Progress lines overwrite each other with `\r`: the log keeps the last of each run.
    let said: String = String::from_utf8_lossy(&said).split('\n').map(|line| line.rsplit('\r').find(|part| !part.trim().is_empty()).unwrap_or("")).collect::<Vec<_>>().join("\n");
    crate::gitlog::finished(logged, status.success() && !cancel.load(Ordering::Relaxed), &stdout, said.as_bytes());
    let stdout = String::from_utf8_lossy(&stdout).into_owned();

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
    use crate::worktree::tests_support::{TempDir, git, temp_repo};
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

        run(&a, &RemoteOp::Fetch(Fetch::Kind(Default::default())), &tx, &cancel).unwrap();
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

    /// A bare repository, and two clones of it on `main`, which has one commit.
    fn clones() -> (TempDir, std::path::PathBuf, std::path::PathBuf) {
        let (tmp, a) = temp_repo();
        let file = |name: &str| tmp.0.join(".git").join(name);
        let (bare, b) = (file("remote.git"), file("b"));
        git(&a, &["commit", "-q", "--allow-empty", "-m", "first"]);
        git(&a, &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]);
        git(&a, &["remote", "add", "origin", bare.to_str().unwrap()]);
        git(&a, &["push", "-q", "-u", "origin", "main"]);
        git(&a, &["clone", "-q", bare.to_str().unwrap(), b.to_str().unwrap()]);
        for (key, value) in [("user.name", "Someone Else"), ("user.email", "else@example.invalid"), ("commit.gpgsign", "false")] {
            git(&b, &["config", key, value]);
        }
        (tmp, a, b)
    }

    fn commit(repo: &Path, message: &str) {
        git(repo, &["commit", "-q", "--allow-empty", "-m", message]);
    }

    /// The messages of `main` in the bare repository, the newest first.
    fn on_remote(a: &Path) -> String {
        git(&a.join(".git/remote.git"), &["log", "--format=%s", "main"]).trim().replace('\n', " ")
    }

    fn push(repo: &Path, op: &RemoteOp) -> Result<String> {
        run(repo, op, &channel().0, &Arc::new(AtomicBool::new(false)))
    }

    #[test]
    fn auto_fetch_brings_commits_and_never_prunes() {
        let (_tmp, a, b) = clones();
        git(&a, &["push", "-q", "origin", "main:gone"]);
        git(&b, &["fetch", "-q"]);
        // Deleted there, and pruning asked for in the config: auto-fetch keeps it.
        git(&a, &["push", "-q", "origin", "--delete", "gone"]);
        git(&b, &["config", "fetch.prune", "true"]);
        commit(&a, "second");
        git(&a, &["push", "-q", "origin", "main"]);
        // What it brought, then nothing new.
        let brought = push(&b, &RemoteOp::AutoFetch(AutoFetch::Current)).unwrap();
        assert!(brought.lines().any(|name| name == "refs/remotes/origin/main"), "{brought}");
        assert_eq!(push(&b, &RemoteOp::AutoFetch(AutoFetch::All)).unwrap(), "");
        let remote_branches = git(&b, &["branch", "-r", "--format=%(refname:short)"]);
        assert!(remote_branches.lines().any(|name| name == "origin/gone"), "{remote_branches}");
        assert_eq!(git(&b, &["log", "-1", "--format=%s", "origin/main"]).trim(), "second");
        // Without a remote there is nothing to do, and nothing fails.
        let (_tmp, alone) = temp_repo();
        assert_eq!(push(&alone, &RemoteOp::AutoFetch(AutoFetch::All)).unwrap(), "");
    }

    #[test]
    fn force_pushes_an_amended_commit() {
        let (_tmp, a, _) = clones();
        commit(&a, "second");
        push(&a, &RemoteOp::Push).unwrap();
        assert!(ForcePush::read(&a, "main").unwrap_err().to_string().contains("a normal push will do"));

        git(&a, &["commit", "-q", "--amend", "--allow-empty", "-m", "better"]);
        let error = push(&a, &RemoteOp::Push).unwrap_err().to_string();
        assert!(needs_force(&error), "{error}");
        let force = ForcePush::read(&a, "main").unwrap();
        assert_eq!((force.title().as_str(), force.dropped, force.added), ("Force push main?", 1, 1));
        assert!(force.question().starts_with("This drops 1 commit from main on origin: what origin/main has and main does not. 1 commit of main"), "{}", force.question());
        // What was asked about is pushed, not what was committed since.
        commit(&a, "later");
        push(&a, &RemoteOp::ForcePush(force)).unwrap();
        assert_eq!(on_remote(&a), "better first");
        let status = worktree::status(&a).unwrap();
        assert_eq!((status.ahead, status.behind), (1, 0));
    }

    #[test]
    fn force_pushes_a_branch_that_was_reset() {
        let (_tmp, a, _) = clones();
        commit(&a, "second");
        commit(&a, "third");
        push(&a, &RemoteOp::Push).unwrap();
        git(&a, &["reset", "-q", "--hard", "HEAD~2"]);
        assert!(needs_force(&push(&a, &RemoteOp::Push).unwrap_err().to_string()));
        let force = ForcePush::read(&a, "main").unwrap();
        assert!(force.question().contains("drops 2 commits from main on origin") && force.question().contains("Nothing comes in their place"), "{}", force.question());
        push(&a, &RemoteOp::ForcePush(force)).unwrap();
        assert_eq!(on_remote(&a), "first");
    }

    /// Someone else pushed, and perhaps a fetch brought it in after the question.
    #[test]
    fn a_force_push_never_drops_what_was_not_asked_about() {
        let (_tmp, a, b) = clones();
        git(&a, &["commit", "-q", "--amend", "--allow-empty", "-m", "better"]);
        let force = ForcePush::read(&a, "main").unwrap();
        commit(&b, "theirs");
        push(&b, &RemoteOp::Push).unwrap();
        // Not known here: force is no answer to this one.
        let error = push(&a, &RemoteOp::Push).unwrap_err().to_string();
        assert!(error.contains("rejected") && !needs_force(&error), "{error}");
        for fetched in [false, true] {
            if fetched {
                push(&a, &RemoteOp::Fetch(Fetch::Kind(Default::default()))).unwrap();
            }
            let error = push(&a, &RemoteOp::ForcePush(force.clone())).unwrap_err().to_string();
            assert!(error.contains("(stale info)") && error.contains("Nothing was overwritten: origin/main has changed"), "{error}");
            assert_eq!(on_remote(&a), "theirs first");
        }
        // Asked again, it counts theirs too.
        assert_eq!(ForcePush::read(&a, "main").unwrap().dropped, 2);

        // Nor does it bring back a branch that was deleted.
        git(&a.join(".git/remote.git"), &["update-ref", "-d", "refs/heads/main"]);
        let force = ForcePush::read(&a, "main").unwrap();
        assert!(push(&a, &RemoteOp::ForcePush(force)).unwrap_err().to_string().contains("(stale info)"));
    }

    #[test]
    fn force_pushes_only_to_the_upstream() {
        let (_tmp, a, _) = clones();
        git(&a, &["commit", "-q", "--amend", "--allow-empty", "-m", "better"]);
        let refused = |why: &str| {
            let error = ForcePush::read(&a, "main").unwrap_err().to_string();
            assert!(error.contains(why), "{error}");
        };
        // Pushed to a fork: the upstream is someone else's.
        let bare = a.join(".git/remote.git");
        git(&a, &["remote", "add", "fork", bare.to_str().unwrap()]);
        git(&a, &["config", "branch.main.pushRemote", "fork"]);
        refused("not set up to push main to its upstream, origin/main");
        git(&a, &["config", "--unset", "branch.main.pushRemote"]);
        git(&a, &["config", "push.default", "nothing"]);
        refused("not set up to push main");
        git(&a, &["config", "--unset", "push.default"]);
        assert!(ForcePush::read(&a, "main").is_ok());
        git(&a, &["branch", "-q", "--unset-upstream"]);
        refused("has no upstream");
        assert!(ForcePush::read(&a, "gone").unwrap_err().to_string().contains("there is no branch gone"));

        // An upstream with another name is named as it is there.
        git(&a, &["push", "-q", "origin", "origin/main:refs/heads/release"]);
        git(&a, &["config", "push.default", "upstream"]);
        git(&a, &["branch", "-q", "--set-upstream-to=origin/release"]);
        let force = ForcePush::read(&a, "main").unwrap();
        assert!(force.question().contains("from release on origin"), "{}", force.question());
        push(&a, &RemoteOp::ForcePush(force)).unwrap();
        assert_eq!(git(&bare, &["log", "--format=%s", "release"]).trim(), "better");
        assert_eq!(on_remote(&a), "first");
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
