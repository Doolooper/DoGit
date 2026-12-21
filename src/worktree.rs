//! The working copy: status, staging, committing and diffs of local changes.
//!
//! Status and all writes go through the `git` command line so the user's own
//! configuration, hooks, credentials and line-ending rules apply exactly as in
//! a terminal. File contents for diffs are read with `gix`. No UI code here.

use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use gix::ObjectId;
use gix::bstr::ByteSlice;

use crate::conflicts::{self, ConflictKind, Operation};
use crate::diff::{self, ChangeKind, FileDiff, Lines, small_blob};
use crate::stop::Stop;

#[derive(Clone, Debug, Default)]
pub struct WorkingStatus {
    /// Checked-out branch, `None` when HEAD is detached.
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    /// The id of HEAD's commit, when there is one.
    pub head: Option<String>,
    /// The upstream had that commit when it was last fetched or pushed to.
    pub pushed: bool,
    pub entries: Vec<StatusEntry>,
    /// A merge, cherry-pick, revert or rebase in progress.
    pub operation: Option<Operation>,
    /// `merge.guitool` or `merge.tool` from git's config, read when there are conflicts.
    pub merge_tool: Option<String>,
    /// The diff tool from git's config, for "Open in" a file's menu.
    pub diff_tool: Option<String>,
    /// The text of git's `commit.template`, for an empty commit box.
    pub commit_template: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StatusEntry {
    pub path: String,
    /// Source path of a staged rename or copy.
    pub orig_path: Option<String>,
    /// Change between HEAD and the index (staged).
    pub staged: Option<ChangeKind>,
    /// Change between the index and the working tree (not staged).
    pub unstaged: Option<ChangeKind>,
    pub untracked: bool,
    /// Unmerged path from a merge, rebase, cherry-pick or stash, and how.
    pub conflict: Option<ConflictKind>,
    /// A conflicted file that still has conflict markers in it.
    pub markers: bool,
    /// A repository of its own: a submodule, or an untracked folder with a `.git`.
    pub nested: bool,
}

impl StatusEntry {
    pub fn is_conflicted(&self) -> bool {
        self.conflict.is_some()
    }

    pub fn is_staged(&self) -> bool {
        self.staged.is_some() && !self.is_conflicted()
    }

    pub fn is_unstaged(&self) -> bool {
        (self.unstaged.is_some() || self.untracked) && !self.is_conflicted()
    }
}

impl WorkingStatus {
    pub fn staged(&self) -> impl Iterator<Item = &StatusEntry> {
        self.entries.iter().filter(|e| e.is_staged())
    }

    pub fn unstaged(&self) -> impl Iterator<Item = &StatusEntry> {
        self.entries.iter().filter(|e| e.is_unstaged())
    }

    pub fn conflicted(&self) -> impl Iterator<Item = &StatusEntry> {
        self.entries.iter().filter(|e| e.is_conflicted())
    }

    /// Why the last commit cannot be amended now, if so.
    pub fn cannot_amend(&self) -> Option<String> {
        match (&self.operation, &self.head) {
            // In a rebase it would be the wrong commit; git refuses in the others.
            (Some(op), _) => Some(format!("Finish or abort {} first", op.kind.noun())),
            (None, None) => Some("There is no commit yet".into()),
            (None, Some(_)) => None,
        }
    }

    /// Why the changes cannot be stashed now, if so.
    pub fn cannot_stash(&self) -> Option<String> {
        match (&self.operation, &self.head) {
            // Git would do it, and forget the operation without a word.
            (Some(op), _) => Some(format!("Finish or abort {} first", op.kind.noun())),
            _ if self.conflicted().next().is_some() => Some("Resolve the conflicts first".into()),
            (None, None) => Some("There is no commit yet".into()),
            (None, Some(_)) => self.entries.is_empty().then(|| "Nothing is changed".into()),
        }
    }

    /// The state of the working copy in a few words, for the tooltip of Changes.
    pub fn about(&self) -> String {
        let files = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
        let conflicts = self.conflicted().count();
        match &self.operation {
            Some(op) => format!("{}, {} in conflict", op.kind.doing(), files(conflicts, "file")),
            None if conflicts > 0 => format!("{} in conflict", files(conflicts, "file")),
            None if self.entries.is_empty() => "working copy clean".into(),
            None => files(self.entries.len(), "changed file"),
        }
    }
}

/// Run `git -C <repo> <args>`, feeding `stdin` if given, and return stdout.
/// Fails with git's own error text when git exits with an error, which also
/// goes to the error log.
pub fn run_git(repo: &Path, args: &[&str], stdin: Option<&[u8]>) -> Result<String> {
    run_git_logged(repo, args, stdin, true)
}

/// `run_git` for a question whose "no" is a normal answer (does HEAD
/// exist?): a failure is not logged.
pub fn probe_git(repo: &Path, args: &[&str]) -> Result<String> {
    run_git_logged(repo, args, None, false)
}

fn run_git_logged(repo: &Path, args: &[&str], stdin: Option<&[u8]>, log: bool) -> Result<String> {
    let mut command = git_command(repo, args);
    command.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() });

    let logged = crate::gitlog::started(repo, args);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(err) => {
            crate::gitlog::finished(logged, false, b"", format!("could not start git: {err}").as_bytes());
            if log {
                crate::errlog::git_failed(repo, args, &format!("could not start git: {err}"));
            }
            return Err(err).context("could not start git; is it installed and on PATH?");
        }
    };
    if let Some(input) = stdin {
        // Write on another thread so a large input can't deadlock against git's output.
        let mut pipe = child.stdin.take().expect("stdin is piped");
        let input = input.to_vec();
        std::thread::spawn(move || {
            let _ = pipe.write_all(&input);
        });
    }
    let output = child.wait_with_output()?;
    crate::gitlog::finished(logged, output.status.success(), &output.stdout, &output.stderr);
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let message = if stderr.trim().is_empty() { stdout.trim() } else { stderr.trim() };
        if log {
            crate::errlog::git_failed(repo, args, message);
        }
        bail!("git {} failed: {}", args.first().unwrap_or(&""), message);
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// `git -C <repo> <args>` with piped output, set up for running from a GUI.
pub fn git_command(repo: &Path, args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(repo)
        .args(args)
        // Never wait for a username/password typed into a terminal nobody can see.
        // Credential helpers (e.g. Git Credential Manager) still show their own windows.
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        // CREATE_NO_WINDOW: don't flash a console window from the GUI.
        command.creation_flags(0x0800_0000);
    }
    command
}

/// Read the working copy status with `git status --porcelain=v2`.
pub fn status(repo: &Path) -> Result<WorkingStatus> {
    let out = run_git(repo, &["status", "--porcelain=v2", "--branch", "-z", "--untracked-files=all"], None)?;
    let mut status = parse_status(&out);
    if let Ok(handle) = gix::open(repo) {
        status.operation = conflicts::in_progress(&handle);
        status.diff_tool = crate::difftool::tool(&handle);
        status.commit_template = crate::commit_help::template(&handle);
        if status.conflicted().next().is_some() {
            status.merge_tool = conflicts::merge_tool(&handle);
        }
    }
    for entry in status.entries.iter_mut().filter(|e| e.conflict.is_some()) {
        entry.markers = std::fs::read(repo.join(&entry.path)).is_ok_and(|text| conflicts::has_markers(&text));
    }
    Ok(status)
}

/// Parse NUL-separated `git status --porcelain=v2 --branch -z` output.
pub fn parse_status(out: &str) -> WorkingStatus {
    let mut status = WorkingStatus::default();
    let mut records = out.split('\0').filter(|r| !r.is_empty());
    while let Some(record) = records.next() {
        if let Some(header) = record.strip_prefix("# ") {
            if let Some(head) = header.strip_prefix("branch.head ") {
                status.branch = (head != "(detached)").then(|| head.to_string());
            } else if let Some(id) = header.strip_prefix("branch.oid ") {
                status.head = (id != "(initial)").then(|| id.to_string());
            } else if let Some(upstream) = header.strip_prefix("branch.upstream ") {
                status.upstream = Some(upstream.to_string());
            } else if let Some(ab) = header.strip_prefix("branch.ab ") {
                for part in ab.split(' ') {
                    if let Some(n) = part.strip_prefix('+') {
                        status.ahead = n.parse().unwrap_or(0);
                        // This line is only there when the upstream is.
                        status.pushed = n == "0";
                    } else if let Some(n) = part.strip_prefix('-') {
                        status.behind = n.parse().unwrap_or(0);
                    }
                }
            }
            continue;
        }
        let mut entry = StatusEntry {
            path: String::new(),
            orig_path: None,
            staged: None,
            unstaged: None,
            untracked: false,
            conflict: None,
            markers: false,
            nested: false,
        };
        match record.as_bytes()[0] {
            // 1 XY sub mH mI mW hH hI path
            b'1' => {
                let fields: Vec<&str> = record.splitn(9, ' ').collect();
                if fields.len() < 9 {
                    continue;
                }
                (entry.staged, entry.unstaged) = parse_xy(fields[1]);
                entry.nested = fields[2].starts_with('S');
                entry.path = fields[8].to_string();
            }
            // 2 XY sub mH mI mW hH hI Xscore path, then the original path as the next record
            b'2' => {
                let fields: Vec<&str> = record.splitn(10, ' ').collect();
                if fields.len() < 10 {
                    continue;
                }
                (entry.staged, entry.unstaged) = parse_xy(fields[1]);
                entry.nested = fields[2].starts_with('S');
                entry.path = fields[9].to_string();
                entry.orig_path = records.next().map(str::to_string);
            }
            // u XY sub m1 m2 m3 mW h1 h2 h3 path
            b'u' => {
                let fields: Vec<&str> = record.splitn(11, ' ').collect();
                if fields.len() < 11 {
                    continue;
                }
                entry.conflict = Some(ConflictKind::from_xy(fields[1]));
                entry.unstaged = Some(ChangeKind::Modified);
                entry.path = fields[10].to_string();
            }
            b'?' => {
                entry.untracked = true;
                entry.path = record[2..].to_string();
                entry.nested = entry.path.ends_with('/');
            }
            _ => continue,
        }
        status.entries.push(entry);
    }
    status.entries.sort_by(|a, b| a.path.cmp(&b.path));
    status
}

fn parse_xy(xy: &str) -> (Option<ChangeKind>, Option<ChangeKind>) {
    let kind = |c: u8| match c {
        b'A' => Some(ChangeKind::Added),
        b'D' => Some(ChangeKind::Deleted),
        b'M' | b'T' => Some(ChangeKind::Modified),
        b'R' => Some(ChangeKind::Renamed),
        b'C' => Some(ChangeKind::Copied),
        _ => None,
    };
    let bytes = xy.as_bytes();
    (kind(bytes[0]), bytes.get(1).copied().and_then(kind))
}

/// NUL-separated pathspec list for `--pathspec-from-file=- --pathspec-file-nul`,
/// which avoids command-line length limits with many files.
pub fn pathspecs(paths: &[String]) -> Vec<u8> {
    let mut out = Vec::new();
    for path in paths {
        // `:(literal)` so names with `*`, `?` or `[` are not treated as patterns.
        out.extend_from_slice(b":(literal)");
        out.extend_from_slice(path.as_bytes());
        out.push(0);
    }
    out
}

/// Stage the given paths, including deletions.
pub fn stage(repo: &Path, paths: &[String]) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    run_git(repo, &["add", "-A", "--pathspec-from-file=-", "--pathspec-file-nul"], Some(&pathspecs(paths)))?;
    Ok(())
}

/// Unstage the given paths, keeping the working-tree changes.
pub fn unstage(repo: &Path, paths: &[String]) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let specs = pathspecs(paths);
    if has_head(repo) {
        run_git(repo, &["restore", "--staged", "--pathspec-from-file=-", "--pathspec-file-nul"], Some(&specs))?;
    } else {
        // Before the first commit there is no HEAD to restore from.
        run_git(
            repo,
            &["rm", "--cached", "-r", "-q", "--ignore-unmatch", "--pathspec-from-file=-", "--pathspec-file-nul"],
            Some(&specs),
        )?;
    }
    Ok(())
}

pub fn stage_all(repo: &Path) -> Result<()> {
    run_git(repo, &["add", "-A"], None)?;
    Ok(())
}

pub fn unstage_all(repo: &Path) -> Result<()> {
    if has_head(repo) {
        run_git(repo, &["reset", "-q"], None)?;
    } else {
        run_git(repo, &["rm", "--cached", "-r", "-q", "--ignore-unmatch", "."], None)?;
    }
    Ok(())
}

/// Commit what is staged with `message`. Hooks and signing run as configured.
/// Returns git's one-line summary of the new commit.
pub fn commit(repo: &Path, message: &str) -> Result<String> {
    let out = run_git(repo, &["commit", "-q", "--cleanup=strip", "-F", "-"], Some(message.as_bytes()))?;
    Ok(last_commit(repo).unwrap_or(out))
}

/// Advice on a commit message's summary (its first line), as it is typed:
/// the text, and whether it is a warning. 50 characters read best; past 72
/// git's tools cut it. A second line that is not empty joins the summary.
pub fn summary_hint(message: &str) -> Option<(String, bool)> {
    let mut lines = message.trim_start_matches(['\n', '\r']).lines();
    let length = lines.next()?.trim_end().chars().count();
    match length {
        73.. => Some((format!("Summary: {length} characters; keep it to 72, 50 reads best"), true)),
        51.. => Some((format!("Summary: {length} characters; 50 reads best"), false)),
        _ if lines.next().is_some_and(|line| !line.trim().is_empty()) => Some(("Leave the second line empty: else it joins the summary".into(), true)),
        _ => None,
    }
}

/// Put what is staged into the last commit, with `message` as its message.
/// Only if that is `head` still: it may have moved since the message was read.
pub fn amend(repo: &Path, head: &str, message: &str) -> Result<String> {
    if run_git(repo, &["rev-parse", "HEAD"], None)?.trim() != head {
        bail!("The last commit is another one now; nothing was amended");
    }
    // Its message can have lines that start with "#", which `strip` would drop.
    let out = run_git(repo, &["commit", "--amend", "-q", "--cleanup=whitespace", "-F", "-"], Some(message.as_bytes()))?;
    Ok(last_commit(repo).unwrap_or(out))
}

fn last_commit(repo: &Path) -> Option<String> {
    Some(run_git(repo, &["log", "-1", "--format=%h %s"], None).ok()?.trim().to_string())
}

pub fn has_head(repo: &Path) -> bool {
    probe_git(repo, &["rev-parse", "--verify", "-q", "HEAD"]).is_ok()
}

/// Diff of one working-copy entry: HEAD → index when `staged`, otherwise
/// index → working tree.
pub fn entry_diff(repo: &gix::Repository, entry: &StatusEntry, staged: bool, options: diff::Options) -> Result<FileDiff> {
    let workdir = repo.workdir().context("bare repository has no working copy")?;
    if let Some(kind) = entry.conflict {
        // Against our side (HEAD), so the conflict markers show as added lines.
        let file = read_worktree(workdir, &entry.path)?;
        if file.is_none() {
            return Ok(FileDiff { note: Some(format!("In conflict: {}. The file is not in the working copy.", kind.describe())), ..FileDiff::default() });
        }
        let sides = without_crlf(head_blob(repo, &entry.path)?.unwrap_or_default(), file.unwrap_or_default());
        let mut diff = diff::diff_file(&entry.path, &sides.old, &sides.new, options);
        diff.note = diff.note.or_else(|| diff.lines.is_empty().then(|| format!("In conflict: {}.", kind.describe())));
        return Ok(diff);
    }
    if !staged && workdir.join(&entry.path).is_dir() {
        return Ok(FileDiff { note: Some("Submodule or nested repository.".into()), ..FileDiff::default() });
    }
    let sides = sides(repo, entry, staged)?;
    Ok(diff::diff_file(&entry.path, &sides.old, &sides.new, options))
}

/// How many lines each entry adds and removes, staged (`true`) or not, as
/// `entry_diff` has it; `None` for conflicts and what is not text.
pub fn count_lines(handle: &gix::ThreadSafeRepository, entries: &[(StatusEntry, bool)], stop: &Stop) -> Result<Vec<Option<Lines>>> {
    // Read once, not for every file.
    let index = handle.to_thread_local().open_index()?;
    Ok(diff::count_lines(handle, entries, stop, |repo, (entry, staged)| entry_lines(repo, &index, entry, *staged)))
}

fn entry_lines(repo: &gix::Repository, index: &gix::index::File, entry: &StatusEntry, staged: bool) -> Option<Lines> {
    if entry.conflict.is_some() || entry.nested {
        return None;
    }
    if staged {
        let old = head_id(repo, entry.orig_path.as_deref().unwrap_or(&entry.path)).ok()?;
        return diff::lines_between(&small_blob(repo, old)?, &small_blob(repo, index_id(index, &entry.path))?);
    }
    let file = repo.workdir()?.join(&entry.path);
    if std::fs::metadata(&file).is_ok_and(|data| !data.is_file() || data.len() > diff::MAX_DIFF_BYTES as u64) {
        return None;
    }
    let old = if entry.untracked { None } else { index_id(index, &entry.path) };
    let sides = without_crlf(small_blob(repo, old)?, read_worktree(repo.workdir()?, &entry.path).ok()?.unwrap_or_default());
    diff::lines_between(&sides.old, &sides.new)
}

/// The two texts whose diff is shown.
pub struct Sides {
    pub old: Vec<u8>,
    pub new: Vec<u8>,
    /// The file as it is, when `new` has other line endings.
    pub raw: Option<Vec<u8>>,
}

/// HEAD's and the staged version of a file, or the staged one and the file.
pub fn sides(repo: &gix::Repository, entry: &StatusEntry, staged: bool) -> Result<Sides> {
    if staged {
        let source = entry.orig_path.as_deref().unwrap_or(&entry.path);
        let (old, new) = (head_blob(repo, source)?, index_blob(repo, &entry.path)?);
        return Ok(Sides { old: old.unwrap_or_default(), new: new.unwrap_or_default(), raw: None });
    }
    let workdir = repo.workdir().context("bare repository has no working copy")?;
    let old = if entry.untracked { None } else { index_blob(repo, &entry.path)? };
    Ok(without_crlf(old.unwrap_or_default(), read_worktree(workdir, &entry.path)?.unwrap_or_default()))
}

/// Ignores CRLF in the working-tree side when the index side uses LF, as Git
/// does with `core.autocrlf`.
fn without_crlf(old: Vec<u8>, new: Vec<u8>) -> Sides {
    if !old.contains_str("\r\n") && new.contains_str("\r\n") {
        Sides { old, new: new.replace("\r\n", "\n"), raw: Some(new) }
    } else {
        Sides { old, new, raw: None }
    }
}

fn head_blob(repo: &gix::Repository, path: &str) -> Result<Option<Vec<u8>>> {
    head_id(repo, path)?.map(|id| Ok(repo.find_blob(id)?.detach().data)).transpose()
}

fn head_id(repo: &gix::Repository, path: &str) -> Result<Option<ObjectId>> {
    let Ok(tree) = repo.head_tree() else {
        // No commits yet.
        return Ok(None);
    };
    match tree.lookup_entry_by_path(path)? {
        Some(entry) if entry.mode().is_blob_or_symlink() => Ok(Some(entry.object_id())),
        _ => Ok(None),
    }
}

fn index_blob(repo: &gix::Repository, path: &str) -> Result<Option<Vec<u8>>> {
    index_id(&repo.open_index()?, path).map(|id| Ok(repo.find_blob(id)?.detach().data)).transpose()
}

fn index_id(index: &gix::index::File, path: &str) -> Option<ObjectId> {
    index.entry_by_path(path.as_bytes().as_bstr()).filter(|entry| !entry.mode.is_submodule()).map(|entry| entry.id)
}

fn read_worktree(workdir: &Path, path: &str) -> Result<Option<Vec<u8>>> {
    match std::fs::read(workdir.join(path)) {
        Ok(data) => Ok(Some(data)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err).with_context(|| format!("could not read {path}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hints_at_a_long_summary() {
        assert_eq!(summary_hint(""), None);
        assert_eq!(summary_hint(&"a".repeat(50)), None);
        assert_eq!(summary_hint(&format!("{}\n\nlonger details {}", "a".repeat(50), "b".repeat(100))), None, "only the first line");
        assert_eq!(summary_hint(&"é".repeat(51)), Some(("Summary: 51 characters; 50 reads best".into(), false)), "characters, not bytes");
        assert_eq!(summary_hint(&format!("\n\n{}", "a".repeat(73))), Some(("Summary: 73 characters; keep it to 72, 50 reads best".into(), true)));
        assert!(summary_hint("Fix it\nand more").is_some_and(|(_, warn)| warn));
        assert_eq!(summary_hint("Fix it\n  \nDetails"), None);
    }

    #[test]
    fn says_the_state_of_the_working_copy() {
        let conflict = "u UU N... 100644 100644 100644 100644 a b c conflict.rs\0";
        assert_eq!(parse_status("").about(), "working copy clean");
        assert_eq!(parse_status("? one.txt\0").about(), "1 changed file");
        assert_eq!(parse_status("? one.txt\0? two.txt\0").about(), "2 changed files");
        // After applying a stash, say: nothing to continue.
        let mut status = parse_status(&format!("? one.txt\0{conflict}"));
        assert_eq!(status.about(), "1 file in conflict");
        status.operation = Some(Operation { kind: crate::conflicts::OpKind::Merge, detail: String::new(), message: String::new() });
        assert_eq!(status.about(), "Merging, 1 file in conflict");
        status.entries.clear();
        assert_eq!(status.about(), "Merging, 0 files in conflict");
    }

    #[test]
    fn says_whether_the_last_commit_can_be_amended() {
        let mut status = parse_status("# branch.oid (initial)\0# branch.head main\0");
        assert_eq!(status.cannot_amend().as_deref(), Some("There is no commit yet"));
        status = parse_status("# branch.oid abc\0# branch.head main\0# branch.upstream origin/main\0");
        // The upstream is gone: nothing says that it has the commit.
        assert_eq!((status.head.as_deref(), status.pushed, status.cannot_amend()), (Some("abc"), false, None));
        assert!(parse_status("# branch.ab +0 -2\0").pushed && !parse_status("# branch.ab +1 -0\0").pushed);
        status.operation = Some(Operation { kind: crate::conflicts::OpKind::Rebase, detail: String::new(), message: String::new() });
        assert!(status.cannot_amend().unwrap().contains("rebase"));
    }

    #[test]
    fn says_whether_the_changes_can_be_stashed() {
        let head = "# branch.oid abc\0# branch.head main\0";
        let why = |text: &str| parse_status(text).cannot_stash();
        assert_eq!(why("# branch.oid (initial)\0# branch.head main\0? one.txt\0").as_deref(), Some("There is no commit yet"));
        assert_eq!(why(head).as_deref(), Some("Nothing is changed"));
        assert_eq!(why(&format!("{head}? one.txt\0")), None);
        // Left by a stash: no operation, and git refuses.
        let conflict = "u UU N... 100644 100644 100644 100644 a b c conflict.rs\0";
        assert_eq!(why(&format!("{head}{conflict}")).as_deref(), Some("Resolve the conflicts first"));
        let mut status = parse_status(&format!("{head}? one.txt\0"));
        status.operation = Some(Operation { kind: crate::conflicts::OpKind::Merge, detail: String::new(), message: String::new() });
        assert!(status.cannot_stash().unwrap().contains("merge"));
    }

    #[test]
    fn amends_the_last_commit_unless_it_moved() {
        use tests_support::{git, temp_repo};
        let (_tmp, repo) = temp_repo();
        let head = || status(&repo).unwrap().head.unwrap();
        for file in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(repo.join(file), "x\n").unwrap();
        }
        git(&repo, &["add", "a.txt"]);
        git(&repo, &["commit", "-q", "--author=Ada <ada@example.invalid>", "-m", "first"]);
        let first = head();

        // With a staged file, the same author, and a line that looks like a comment.
        git(&repo, &["add", "b.txt"]);
        assert!(amend(&repo, &first, "better\n\n# Heading\n").unwrap().ends_with(" better"));
        assert_eq!(git(&repo, &["log", "--format=%an %B"]).trim(), "Ada better\n\n# Heading");
        assert_eq!(git(&repo, &["show", "--name-only", "--format="]).trim(), "a.txt\nb.txt");
        assert_eq!(status(&repo).unwrap().unstaged().count(), 1);

        // It is another commit now.
        assert!(amend(&repo, &first, "wrong").unwrap_err().to_string().contains("another one"));
        assert_eq!(git(&repo, &["log", "--format=%s"]).trim(), "better");
        // Only the message.
        amend(&repo, &head(), "again").unwrap();
        assert_eq!(git(&repo, &["log", "--format=%s"]).trim(), "again");
    }

    #[test]
    fn parses_porcelain_v2() {
        let out = concat!(
            "# branch.oid 1234\0",
            "# branch.head main\0",
            "# branch.upstream origin/main\0",
            "# branch.ab +2 -1\0",
            "1 M. N... 100644 100644 100644 aaa bbb src/staged.rs\0",
            "1 .M N... 100644 100644 100644 aaa aaa src/unstaged file.rs\0",
            "1 MM N... 100644 100644 100644 aaa bbb both.rs\0",
            "2 R. N... 100644 100644 100644 aaa aaa R100 new name.rs\0old name.rs\0",
            "u UU N... 100644 100644 100644 100644 a b c conflict.rs\0",
            "? notes.txt\0",
        );
        let status = parse_status(out);
        assert_eq!(status.branch.as_deref(), Some("main"));
        assert_eq!(status.upstream.as_deref(), Some("origin/main"));
        assert_eq!((status.ahead, status.behind), (2, 1));

        let staged: Vec<&str> = status.staged().map(|e| e.path.as_str()).collect();
        assert_eq!(staged, ["both.rs", "new name.rs", "src/staged.rs"]);
        let unstaged: Vec<&str> = status.unstaged().map(|e| e.path.as_str()).collect();
        assert_eq!(unstaged, ["both.rs", "notes.txt", "src/unstaged file.rs"]);
        let conflicted: Vec<(&str, Option<ConflictKind>)> = status.conflicted().map(|e| (e.path.as_str(), e.conflict)).collect();
        assert_eq!(conflicted, [("conflict.rs", Some(ConflictKind::BothModified))]);

        let rename = status.entries.iter().find(|e| e.path == "new name.rs").unwrap();
        assert_eq!(rename.orig_path.as_deref(), Some("old name.rs"));
        assert_eq!(rename.staged, Some(ChangeKind::Renamed));
    }

    #[test]
    fn detached_head_has_no_branch() {
        assert_eq!(parse_status("# branch.head (detached)\0").branch, None);
    }

    #[test]
    fn crlf_worktree_matches_lf_index() {
        let diff = |new: &[u8]| {
            let sides = without_crlf(b"a\nb\n".to_vec(), new.to_vec());
            diff::diff_file("a.txt", &sides.old, &sides.new, diff::Options::default())
        };
        assert!(diff(b"a\r\nb\r\n").note.is_some());
        assert_eq!(diff(b"a\r\nc\r\n").additions, 1);
    }

    /// Stage, unstage and commit in a throwaway repository.
    #[test]
    fn stage_unstage_commit_round_trip() {
        let dir = std::env::temp_dir().join(format!("dogit-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let git = |args: &[&str]| run_git(&dir, args, None).unwrap();
        git(&["init", "-q", "-b", "main"]);
        git(&["config", "user.name", "DoGit Test"]);
        git(&["config", "user.email", "test@example.invalid"]);
        git(&["config", "commit.gpgsign", "false"]);
        git(&["config", "core.autocrlf", "false"]);

        std::fs::write(dir.join("a.txt"), "one\n").unwrap();
        std::fs::write(dir.join("b [1].txt"), "two\n").unwrap();
        let s = status(&dir).unwrap();
        assert_eq!(s.unstaged().count(), 2);
        assert!(s.entries.iter().all(|e| e.untracked));

        stage(&dir, &["a.txt".into(), "b [1].txt".into()]).unwrap();
        assert_eq!(status(&dir).unwrap().staged().count(), 2);

        // Unstaging before the first commit uses `git rm --cached`.
        unstage(&dir, &["b [1].txt".into()]).unwrap();
        let s = status(&dir).unwrap();
        assert_eq!(s.staged().map(|e| e.path.as_str()).collect::<Vec<_>>(), ["a.txt"]);

        let summary = commit(&dir, "First commit\n\nBody.").unwrap();
        assert!(summary.ends_with("First commit"), "{summary}");

        std::fs::write(dir.join("a.txt"), "one\nmore\n").unwrap();
        stage_all(&dir).unwrap();
        let s = status(&dir).unwrap();
        assert_eq!(s.staged().count(), 2);

        // The staged diff of a.txt shows the added line.
        let repo = gix::open(&dir).unwrap();
        let entry = s.entries.iter().find(|e| e.path == "a.txt").unwrap();
        let d = entry_diff(&repo, entry, true, diff::Options::default()).unwrap();
        assert_eq!((d.additions, d.deletions), (1, 0));

        unstage_all(&dir).unwrap();
        let s = status(&dir).unwrap();
        assert_eq!(s.staged().count(), 0);
        let entry = s.entries.iter().find(|e| e.path == "a.txt").unwrap();
        assert_eq!(entry_diff(&repo, entry, false, diff::Options::default()).unwrap().additions, 1);

        assert!(commit(&dir, "nothing staged").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Throwaway repositories for tests in any module.
#[cfg(test)]
pub mod tests_support {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// The tests read `tests/gitconfig` in place of the developer's global
    /// config, whose template, autostash and so on would change what they
    /// see. For the whole process, as git and gix both read the variable. Not
    /// for the timings of a real repository, which are as the user has them.
    #[ctor::ctor(unsafe)]
    fn own_git_config() {
        if std::env::var_os("DOGIT_TEST_REPO").is_none() {
            // SAFETY: this runs before `main`, so there is no other thread.
            unsafe { std::env::set_var("GIT_CONFIG_GLOBAL", concat!(env!("CARGO_MANIFEST_DIR"), "/tests/gitconfig")) };
        }
    }

    #[test]
    fn the_developers_git_config_is_not_read() {
        let (_tmp, repo) = temp_repo();
        assert_eq!(git(&repo, &["config", "--global", "user.email"]).trim(), "test@example.invalid");
        let handle = gix::open(&repo).unwrap();
        assert_eq!(handle.config_snapshot().string("init.defaultBranch").unwrap().to_string(), "main");
        assert!(handle.config_snapshot().string("commit.template").is_none());
    }

    /// Deletes the folder when dropped.
    pub struct TempDir(pub PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// An empty folder unique to this test.
    pub fn temp_dir() -> TempDir {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("dogit-t-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        TempDir(dir)
    }

    /// A new repository on branch `main` with a test identity and no signing.
    pub fn temp_repo() -> (TempDir, PathBuf) {
        let tmp = temp_dir();
        let repo = tmp.0.clone();
        git(&repo, &["init", "-q", "-b", "main"]);
        git(&repo, &["config", "user.name", "DoGit Test"]);
        git(&repo, &["config", "user.email", "test@example.invalid"]);
        git(&repo, &["config", "commit.gpgsign", "false"]);
        git(&repo, &["config", "tag.gpgsign", "false"]);
        // Files read back are compared byte for byte; Git for Windows would write CRLF.
        git(&repo, &["config", "core.autocrlf", "false"]);
        (tmp, repo)
    }

    /// Run git in `repo` and return stdout; panics with git's message on failure.
    pub fn git(repo: &Path, args: &[&str]) -> String {
        super::run_git(repo, args, None).unwrap_or_else(|e| panic!("{e:#}"))
    }
}
