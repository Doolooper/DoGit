//! Stashes: the list (read with `gix` from the `refs/stash` reflog), the
//! files of one stash, and stashing, applying, popping and dropping through
//! the `git` CLI. UI-free; `stashes.rs` draws it.

use std::path::Path;

use anyhow::{Context, Result, bail};
use gix::ObjectId;

use crate::diff::{self, ChangeKind, FileChange};
use crate::worktree::{WorkingStatus, run_git};

/// One entry of `git stash list`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stash {
    /// N in `stash@{N}`: 0 is the newest.
    pub index: usize,
    pub id: ObjectId,
    /// The message given, or "WIP on <commit> <subject>" for one without.
    pub title: String,
    /// The branch it was made on; `None` when HEAD was detached.
    pub branch: Option<String>,
    /// When it was made, seconds since the Unix epoch.
    pub time_seconds: i64,
    /// UTC offset of that time, in seconds.
    pub time_offset: i32,
}

/// The stashes, newest first; empty when there are none.
pub fn list(repo: &gix::Repository) -> Result<Vec<Stash>> {
    let Some(reference) = repo.try_find_reference("refs/stash")? else {
        return Ok(Vec::new());
    };
    let mut log = reference.log_iter();
    let Some(lines) = log.rev()? else {
        return Ok(Vec::new());
    };
    let mut stashes = Vec::new();
    for (index, line) in lines.enumerate() {
        let line = line.context("reading the stash list")?;
        let (branch, title) = parse_message(&line.message.to_string());
        let time = line.signature.time;
        stashes.push(Stash { index, id: line.new_oid, title, branch, time_seconds: time.seconds, time_offset: time.offset });
    }
    Ok(stashes)
}

/// Split git's reflog message ("On main: my message", "WIP on main: 1a2b3c4
/// subject") into the branch and what to show.
fn parse_message(message: &str) -> (Option<String>, String) {
    let (wip, rest) = match message.strip_prefix("WIP on ") {
        Some(rest) => (true, rest),
        None => match message.strip_prefix("On ") {
            Some(rest) => (false, rest),
            None => return (None, message.to_string()),
        },
    };
    let Some((branch, text)) = rest.split_once(": ") else {
        return (None, message.to_string());
    };
    let branch = (branch != "(no branch)").then(|| branch.to_string());
    let title = if wip { format!("WIP on {text}") } else { text.to_string() };
    (branch, title)
}

/// The files a stash holds: its changes against the commit it was made on,
/// then the untracked files it took (`-u`), as added.
pub fn changes(repo: &gix::Repository, id: ObjectId) -> Result<Vec<FileChange>> {
    let mut files = diff::commit_changes(repo, id)?;
    let commit = repo.find_commit(id).context("stash not found")?;
    if let Some(untracked) = commit.parent_ids().nth(2) {
        let tree = repo.find_commit(untracked)?.tree()?;
        let mut more: Vec<FileChange> = diff::tree_changes(repo, None, &tree)?
            .into_iter()
            .filter(|f| f.kind == ChangeKind::Added && !files.iter().any(|t| t.path == f.path))
            .collect();
        more.sort_by(|a, b| a.path.cmp(&b.path));
        files.extend(more);
    }
    Ok(files)
}

/// What a new stash takes from the working copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Include {
    /// Staged and unstaged changes to tracked files (`git stash push`).
    Tracked,
    /// Those and untracked files (`--include-untracked`).
    Untracked,
    /// Only the staged changes (`--staged`, git 2.35 or later).
    Staged,
}

impl Include {
    pub const ALL: [Include; 3] = [Include::Tracked, Include::Untracked, Include::Staged];

    /// What to offer first: untracked files too when there is nothing else.
    pub fn fitting(status: &WorkingStatus) -> Include {
        if status.entries.iter().all(|entry| entry.untracked) { Include::Untracked } else { Include::Tracked }
    }

    pub fn label(self) -> &'static str {
        match self {
            Include::Tracked => "Changes to tracked files",
            Include::Untracked => "Also untracked files",
            Include::Staged => "Only staged changes",
        }
    }
}

/// The git arguments for a new stash.
pub fn push_args(message: &str, include: Include) -> Vec<String> {
    let mut args = vec!["stash".to_string(), "push".to_string()];
    match include {
        Include::Tracked => {}
        Include::Untracked => args.push("--include-untracked".into()),
        Include::Staged => args.push("--staged".into()),
    }
    let message = message.trim();
    if !message.is_empty() {
        args.extend(["-m".to_string(), message.to_string()]);
    }
    args
}

/// Stash the working copy. Git exits fine with nothing to stash; that is an error here.
pub fn push(repo: &Path, message: &str, include: Include) -> Result<()> {
    let args = push_args(message, include);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = run_git(repo, &args, None)?;
    if out.contains("No local changes to save") {
        bail!("Nothing to stash");
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StashOp {
    /// Put the changes back and keep the stash.
    Apply,
    /// Put the changes back and drop the stash (kept if that stops on conflicts).
    Pop,
    /// Delete the stash.
    Drop,
}

impl StashOp {
    fn verb(self) -> &'static str {
        match self {
            StashOp::Apply => "apply",
            StashOp::Pop => "pop",
            StashOp::Drop => "drop",
        }
    }

    pub fn running(self) -> &'static str {
        match self {
            StashOp::Apply => "Applying",
            StashOp::Pop => "Popping",
            StashOp::Drop => "Dropping",
        }
    }

    pub fn done(self) -> &'static str {
        match self {
            StashOp::Apply => "Applied",
            StashOp::Pop => "Popped",
            StashOp::Drop => "Dropped",
        }
    }
}

/// Run `op` on `stash@{index}`, first checking that it is still the stash
/// `id`: another tool may have stashed or dropped since the list was read.
/// With `staged`, Apply and Pop also put back what was staged as staged
/// (`--index`); without, everything comes back unstaged, as git does.
pub fn run(repo: &Path, op: StashOp, index: usize, id: ObjectId, staged: bool) -> Result<()> {
    let name = still(repo, index, id)?;
    let mut args = vec!["stash", op.verb()];
    if staged && op != StashOp::Drop {
        args.push("--index");
    }
    args.push(&name);
    run_git(repo, &args, None).map(drop)
}

/// Whether the stash `id` holds staged changes: its second parent (the
/// index when it was made) differs from the commit it was made on.
pub fn has_staged(repo: &gix::Repository, id: ObjectId) -> Result<bool> {
    let commit = repo.find_commit(id).context("stash not found")?;
    let parents: Vec<ObjectId> = commit.parent_ids().map(|id| id.detach()).collect();
    let [base, index, ..] = parents[..] else { return Ok(false) };
    let tree = |id: ObjectId| -> Result<ObjectId> { Ok(repo.find_commit(id)?.tree_id()?.detach()) };
    Ok(tree(base)? != tree(index)?)
}

/// Check out a new branch `branch` at the commit `stash@{index}` was made
/// on, and put the stash's changes back there; it is dropped if that goes
/// cleanly (`git stash branch`). The name is checked with
/// `commit_ops::check_name` first, so it cannot be taken for an option.
pub fn branch(repo: &Path, branch: &str, index: usize, id: ObjectId) -> Result<()> {
    let name = still(repo, index, id)?;
    run_git(repo, &["stash", "branch", branch, &name], None).map(drop)
}

/// `stash@{index}`, if it is still the stash `id`: another tool may have
/// stashed or dropped since the list was read.
fn still(repo: &Path, index: usize, id: ObjectId) -> Result<String> {
    let name = format!("stash@{{{index}}}");
    let now = crate::worktree::probe_git(repo, &["rev-parse", "--verify", "--quiet", &name]).unwrap_or_default();
    if ObjectId::from_hex(now.trim().as_bytes()).ok() != Some(id) {
        bail!("The stash list changed; nothing was done. Look at it again.");
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::tests_support::{git, temp_repo};

    #[test]
    fn messages() {
        assert_eq!(parse_message("On main: half done"), (Some("main".into()), "half done".into()));
        assert_eq!(parse_message("WIP on feature/x: 1a2b3c4 Add it"), (Some("feature/x".into()), "WIP on 1a2b3c4 Add it".into()));
        assert_eq!(parse_message("WIP on (no branch): 1a2b3c4 Add it"), (None, "WIP on 1a2b3c4 Add it".into()));
        assert_eq!(parse_message("On main: a: b"), (Some("main".into()), "a: b".into()));
        assert_eq!(parse_message("something else"), (None, "something else".into()));
    }

    #[test]
    fn push_arguments() {
        assert_eq!(push_args("", Include::Tracked).join(" "), "stash push");
        assert_eq!(push_args("  wip ", Include::Untracked).join(" "), "stash push --include-untracked -m wip");
        assert_eq!(push_args("x", Include::Staged).join(" "), "stash push --staged -m x");
    }

    #[test]
    fn offers_untracked_files_when_there_is_nothing_else() {
        let status = crate::worktree::parse_status;
        let changed = "1 .M N... 100644 100644 100644 a b a.txt\0";
        assert_eq!(Include::fitting(&status(changed)), Include::Tracked);
        assert_eq!(Include::fitting(&status(&format!("{changed}? new.txt\0"))), Include::Tracked);
        assert_eq!(Include::fitting(&status("? new.txt\0")), Include::Untracked);
    }

    fn open(dir: &Path) -> gix::Repository {
        gix::open(dir).unwrap()
    }

    /// Stash, list, read the files, apply, pop and drop in a real repository.
    #[test]
    fn stash_round_trip() {
        let (_tmp, dir) = temp_repo();
        let dir = dir.as_path();
        std::fs::write(dir.join("a.txt"), "one\n").unwrap();
        git(dir, &["add", "a.txt"]);
        git(dir, &["commit", "-q", "-m", "first"]);
        assert!(list(&open(dir)).unwrap().is_empty());
        assert!(push(dir, "", Include::Tracked).is_err(), "nothing to stash");

        // Two stashes: a change to a.txt, then a new untracked file.
        std::fs::write(dir.join("a.txt"), "two\n").unwrap();
        push(dir, "edit a", Include::Tracked).unwrap();
        std::fs::write(dir.join("new.txt"), "new\n").unwrap();
        push(dir, "", Include::Untracked).unwrap();
        assert!(!dir.join("new.txt").exists());

        let stashes = list(&open(dir)).unwrap();
        assert_eq!(stashes.len(), 2);
        assert_eq!((stashes[0].index, stashes[0].title.as_str()), (0, &*format!("WIP on {}", git(dir, &["log", "-1", "--format=%h %s"]).trim())));
        assert_eq!((stashes[1].index, stashes[1].title.as_str()), (1, "edit a"));
        assert_eq!(stashes[1].branch.as_deref(), Some("main"));
        assert_eq!(stashes[0].id.to_string(), git(dir, &["rev-parse", "stash@{0}"]).trim());

        let paths = |id| changes(&open(dir), id).unwrap().into_iter().map(|f| (f.kind, f.path)).collect::<Vec<_>>();
        assert_eq!(paths(stashes[1].id), vec![(ChangeKind::Modified, "a.txt".to_string())]);
        assert_eq!(paths(stashes[0].id), vec![(ChangeKind::Added, "new.txt".to_string())]);

        // A stale index is refused.
        assert!(run(dir, StashOp::Drop, 0, stashes[1].id, false).is_err());
        run(dir, StashOp::Apply, 1, stashes[1].id, false).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "two\n");
        assert_eq!(list(&open(dir)).unwrap().len(), 2, "apply keeps it");
        run(dir, StashOp::Pop, 0, stashes[0].id, false).unwrap();
        assert!(dir.join("new.txt").exists());
        let left = list(&open(dir)).unwrap();
        assert_eq!(left.len(), 1);
        run(dir, StashOp::Drop, 0, left[0].id, true).unwrap();
        assert!(list(&open(dir)).unwrap().is_empty());

        // Only staged changes.
        std::fs::write(dir.join("a.txt"), "three\n").unwrap();
        git(dir, &["add", "a.txt"]);
        std::fs::write(dir.join("new.txt"), "changed\n").unwrap();
        push(dir, "staged", Include::Staged).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "one\n");
        assert_eq!(std::fs::read_to_string(dir.join("new.txt")).unwrap(), "changed\n", "untracked left alone");
    }

    /// What was staged comes back staged only when asked.
    #[test]
    fn apply_keeps_what_was_staged() {
        let (_tmp, dir) = temp_repo();
        let dir = dir.as_path();
        std::fs::write(dir.join("a.txt"), "one\n").unwrap();
        std::fs::write(dir.join("b.txt"), "one\n").unwrap();
        git(dir, &["add", "."]);
        git(dir, &["commit", "-q", "-m", "first"]);
        std::fs::write(dir.join("b.txt"), "two\n").unwrap();
        push(dir, "unstaged only", Include::Tracked).unwrap();
        std::fs::write(dir.join("a.txt"), "two\n").unwrap();
        git(dir, &["add", "a.txt"]);
        std::fs::write(dir.join("b.txt"), "two\n").unwrap();
        push(dir, "both", Include::Tracked).unwrap();
        let stashes = list(&open(dir)).unwrap();
        assert!(has_staged(&open(dir), stashes[0].id).unwrap());
        assert!(!has_staged(&open(dir), stashes[1].id).unwrap());

        let staged = || git(dir, &["diff", "--cached", "--name-only"]);
        run(dir, StashOp::Apply, 0, stashes[0].id, false).unwrap();
        assert_eq!(staged(), "", "git's way: all unstaged");
        git(dir, &["checkout", "--", "."]);
        run(dir, StashOp::Pop, 0, stashes[0].id, true).unwrap();
        assert_eq!(staged(), "a.txt\n");
        assert_eq!(git(dir, &["diff", "--name-only"]), "b.txt\n");
        assert_eq!(list(&open(dir)).unwrap().len(), 1, "popped");
    }

    /// A branch from a stash starts where the stash was made, with its changes.
    #[test]
    fn branch_from_a_stash() {
        let (_tmp, dir) = temp_repo();
        let dir = dir.as_path();
        std::fs::write(dir.join("a.txt"), "one\n").unwrap();
        git(dir, &["add", "a.txt"]);
        git(dir, &["commit", "-q", "-m", "first"]);
        let first = git(dir, &["rev-parse", "HEAD"]);
        std::fs::write(dir.join("a.txt"), "one\nstashed\n").unwrap();
        push(dir, "wip", Include::Tracked).unwrap();
        std::fs::write(dir.join("a.txt"), "two\n").unwrap();
        git(dir, &["commit", "-q", "-am", "second"]);
        let stash = list(&open(dir)).unwrap().remove(0);

        assert!(branch(dir, "fix", 1, stash.id).is_err(), "a stale index");
        assert!(branch(dir, "main", 0, stash.id).is_err(), "the branch is there");
        assert_eq!(list(&open(dir)).unwrap().len(), 1, "kept when it fails");
        branch(dir, "fix", 0, stash.id).unwrap();
        assert_eq!(git(dir, &["branch", "--show-current"]).trim(), "fix");
        assert_eq!(git(dir, &["rev-parse", "HEAD"]), first);
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "one\nstashed\n");
        assert!(list(&open(dir)).unwrap().is_empty(), "dropped");
    }
}
