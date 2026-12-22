//! What the history's right-click menu does to a commit: check it out,
//! put a branch or tag on it, cherry-pick or revert it, merge it into the
//! current branch or rebase that onto it, undo it when it is the last one, or
//! reset the current branch to it. Every one runs through the `git` CLI, like the
//! other writes, so the user's hooks and config apply.
//!
//! Which operations ask first, what they say, the git arguments and the
//! name checks are plain code with tests; the menu and dialogs are in
//! `app.rs`.

use std::path::Path;

use anyhow::{Result, ensure};
use gix::ObjectId;

use crate::bisecting::{self, Mark};
use crate::worktree::run_git;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetMode {
    /// Keep the changes staged.
    Soft,
    /// Keep the changes, unstaged.
    Mixed,
    /// Throw the changes away.
    Hard,
}

impl ResetMode {
    pub fn name(self) -> &'static str {
        match self {
            ResetMode::Soft => "Soft",
            ResetMode::Mixed => "Mixed",
            ResetMode::Hard => "Hard",
        }
    }

    fn flag(self) -> &'static str {
        match self {
            ResetMode::Soft => "--soft",
            ResetMode::Mixed => "--mixed",
            ResetMode::Hard => "--hard",
        }
    }

    /// What happens to the changes after the commit.
    pub fn keeps(self) -> &'static str {
        match self {
            ResetMode::Soft => "keep their changes, staged",
            ResetMode::Mixed => "keep their changes, unstaged",
            ResetMode::Hard => "are dropped, with all uncommitted changes",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommitOp {
    /// `git switch --detach <commit>`
    Checkout,
    /// `git branch <name> <commit>`, or `git switch -c` to check it out too.
    NewBranch { name: String, checkout: bool },
    /// `git tag <name> <commit>`: a lightweight tag, or with a message an
    /// annotated one (`-a -m`).
    NewTag { name: String, message: String },
    /// `git cherry-pick <commit>` onto the current branch.
    CherryPick,
    /// `git revert --no-edit <commit>`: a new commit undoing it.
    Revert,
    /// `git merge --no-edit <commit>` into the current branch.
    Merge,
    /// `git rebase <commit>`: the current branch's own commits made again on it.
    Rebase,
    /// `git reset --soft <commit>~1`: the last commit goes, its changes stay staged.
    Undo,
    /// `git reset --soft|--mixed|--hard <commit>`
    Reset(ResetMode),
    /// `git bisect good|bad|skip <commit>`, after `git bisect start` for the first.
    Bisect(Mark),
    /// `git bisect reset`: back to what was checked out before.
    BisectStop,
}

impl CommitOp {
    /// The git command line (after `git`). A merge commit needs a parent
    /// to cherry-pick or revert against: the first, the branch it was merged into.
    pub fn args(&self, id: ObjectId, is_merge: bool) -> Vec<String> {
        let id = id.to_string();
        let mainline = |mut args: Vec<String>| {
            if is_merge {
                args.extend(["-m".into(), "1".into()]);
            }
            args
        };
        match self {
            CommitOp::Checkout => vec!["switch".into(), "--detach".into(), id],
            CommitOp::NewBranch { name, checkout: false } => vec!["branch".into(), "--".into(), name.clone(), id],
            CommitOp::NewBranch { name, checkout: true } => vec!["switch".into(), "-c".into(), name.clone(), id],
            CommitOp::NewTag { name, message } if message.trim().is_empty() => vec!["tag".into(), "--".into(), name.clone(), id],
            CommitOp::NewTag { name, message } => vec!["tag".into(), "-a".into(), "-m".into(), message.trim().into(), "--".into(), name.clone(), id],
            CommitOp::CherryPick => {
                let mut args = mainline(vec!["cherry-pick".into()]);
                args.push(id);
                args
            }
            CommitOp::Revert => {
                let mut args = mainline(vec!["revert".into(), "--no-edit".into()]);
                args.push(id);
                args
            }
            CommitOp::Merge => vec!["merge".into(), "--no-edit".into(), id],
            CommitOp::Rebase => vec!["rebase".into(), id],
            CommitOp::Undo => vec!["reset".into(), "--soft".into(), format!("{id}~1")],
            CommitOp::Reset(mode) => vec!["reset".into(), mode.flag().into(), id],
            CommitOp::Bisect(mark) => vec!["bisect".into(), mark.word().into(), id],
            CommitOp::BisectStop => vec!["bisect".into(), "reset".into()],
        }
    }

    /// Text for a confirmation, if this asks first. `short` is the commit's
    /// short id, `branch` the current branch (`None` when detached).
    pub fn confirmation(&self, short: &str, branch: Option<&str>) -> Option<String> {
        match self {
            CommitOp::Checkout => Some(format!(
                "Check out {short}? This leaves you on no branch (a detached HEAD); new commits there belong to no branch until you create one."
            )),
            CommitOp::Reset(mode) => {
                let target = branch.map_or_else(|| "HEAD".to_string(), |b| format!("branch {b}"));
                Some(format!("Reset {target} to {short}? Commits after it leave the branch and {}.", mode.keeps()))
            }
            CommitOp::Merge => {
                let into = branch.unwrap_or("the checked-out commit");
                Some(format!("Merge {short} into {into}? If both change the same lines, it stops for you to resolve them in Changes."))
            }
            CommitOp::Rebase => {
                let what = branch.map_or_else(|| "the checked-out commit".to_string(), |b| format!("branch {b}"));
                Some(format!(
                    "Rebase {what} onto {short}? Its commits that {short} has not are made again on top of it, with new hashes; if one changes the same lines, it stops for you to resolve them in Changes."
                ))
            }
            _ => None,
        }
    }

    /// What the menu says while it runs.
    pub fn running(&self, short: &str) -> String {
        match self {
            CommitOp::Checkout => format!("Checking out {short}…"),
            CommitOp::NewBranch { name, .. } => format!("Creating branch {name}…"),
            CommitOp::NewTag { name, .. } => format!("Creating tag {name}…"),
            CommitOp::CherryPick => format!("Cherry-picking {short}…"),
            CommitOp::Revert => format!("Reverting {short}…"),
            CommitOp::Merge => format!("Merging {short}…"),
            CommitOp::Rebase => format!("Rebasing onto {short}…"),
            CommitOp::Undo => format!("Undoing {short}…"),
            CommitOp::Reset(mode) => format!("Resetting ({}) to {short}…", mode.name().to_lowercase()),
            CommitOp::Bisect(mark) => format!("Marking {short} {}…", mark.word()),
            CommitOp::BisectStop => "Ending the bisect…".into(),
        }
    }

    /// What it says when done.
    pub fn done(&self, short: &str) -> String {
        match self {
            CommitOp::Checkout => format!("Checked out {short}"),
            CommitOp::NewBranch { name, checkout: true } => format!("Created and checked out {name}"),
            CommitOp::NewBranch { name, checkout: false } => format!("Created branch {name}"),
            CommitOp::NewTag { name, .. } => format!("Created tag {name}"),
            CommitOp::CherryPick => format!("Cherry-picked {short}"),
            CommitOp::Revert => format!("Reverted {short}"),
            CommitOp::Merge => format!("Merged {short}"),
            CommitOp::Rebase => format!("Rebased onto {short}"),
            CommitOp::Undo => format!("Undid {short}; its changes are staged"),
            CommitOp::Reset(mode) => format!("Reset ({}) to {short}", mode.name().to_lowercase()),
            CommitOp::Bisect(Mark::Skip) => format!("Skipped {short}"),
            CommitOp::Bisect(mark) => format!("Marked {short} {}", mark.word()),
            CommitOp::BisectStop => "Ended the bisect".into(),
        }
    }

    /// After it, select the new HEAD (it moved), or keep the selected commit.
    pub fn moves_head(&self) -> bool {
        !matches!(self, CommitOp::NewBranch { checkout: false, .. } | CommitOp::NewTag { .. })
    }
}

/// Run `op` on commit `id`. Git's own message is the error, including its
/// hints when a cherry-pick or revert stops on conflicts.
pub fn run(repo: &Path, op: &CommitOp, id: ObjectId, is_merge: bool) -> Result<()> {
    match op {
        CommitOp::Bisect(mark) => return bisecting::mark(repo, *mark, id),
        CommitOp::BisectStop => return bisecting::stop(repo),
        // One made meanwhile, in a terminal, would go with it.
        CommitOp::Undo => ensure!(ObjectId::from_hex(run_git(repo, &["rev-parse", "HEAD"], None)?.trim().as_bytes())? == id, "It is not the last commit any more"),
        _ => {}
    }
    let args = op.args(id, is_merge);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    run_git(repo, &args, None).map(drop)
}

/// A quick check of a new branch or tag name, so the dialog can say what is
/// wrong as you type. Git checks again (`git check-ref-format` rules).
pub fn check_name(name: &str) -> Result<(), &'static str> {
    if name.is_empty() {
        return Err("Enter a name");
    }
    if name.chars().any(|c| c.is_whitespace() || c.is_control() || "~^:?*[\\".contains(c)) {
        return Err("No spaces or any of ~ ^ : ? * [ \\");
    }
    if name.starts_with('-') || name.starts_with('/') || name.ends_with('/') || name.ends_with('.') {
        return Err("Cannot start with - or /, or end with / or .");
    }
    if name.contains("..") || name.contains("//") || name.contains("@{") || name == "@" {
        return Err("No .., //, @{ or a lone @");
    }
    if name.split('/').any(|part| part.starts_with('.') || part.ends_with(".lock")) {
        return Err("No part may start with . or end with .lock");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::tests_support::{git, temp_repo};

    fn id(hex: &str) -> ObjectId {
        ObjectId::from_hex(hex.as_bytes()).unwrap()
    }

    const A: &str = "1111111111111111111111111111111111111111";

    #[test]
    fn git_arguments() {
        let a = id(A);
        let args = |op: CommitOp, merge| op.args(a, merge).join(" ");
        assert_eq!(args(CommitOp::Checkout, false), format!("switch --detach {A}"));
        assert_eq!(args(CommitOp::NewBranch { name: "x".into(), checkout: false }, false), format!("branch -- x {A}"));
        assert_eq!(args(CommitOp::NewBranch { name: "x".into(), checkout: true }, false), format!("switch -c x {A}"));
        assert_eq!(args(CommitOp::NewTag { name: "v1".into(), message: " ".into() }, false), format!("tag -- v1 {A}"));
        assert_eq!(args(CommitOp::NewTag { name: "v1".into(), message: "First -release ".into() }, false), format!("tag -a -m First -release -- v1 {A}"));
        assert_eq!(args(CommitOp::CherryPick, false), format!("cherry-pick {A}"));
        assert_eq!(args(CommitOp::CherryPick, true), format!("cherry-pick -m 1 {A}"));
        assert_eq!(args(CommitOp::Revert, true), format!("revert --no-edit -m 1 {A}"));
        assert_eq!(args(CommitOp::Reset(ResetMode::Hard), false), format!("reset --hard {A}"));
        assert_eq!(args(CommitOp::Undo, false), format!("reset --soft {A}~1"));
        assert_eq!(args(CommitOp::Merge, true), format!("merge --no-edit {A}"));
        assert_eq!(args(CommitOp::Rebase, false), format!("rebase {A}"));
    }

    #[test]
    fn which_ask_first() {
        assert!(CommitOp::Checkout.confirmation("1a2b", Some("main")).is_some());
        let hard = CommitOp::Reset(ResetMode::Hard).confirmation("1a2b", Some("main")).unwrap();
        assert!(hard.contains("branch main") && hard.contains("dropped"));
        assert!(CommitOp::Reset(ResetMode::Soft).confirmation("1a2b", None).unwrap().starts_with("Reset HEAD"));
        assert!(CommitOp::CherryPick.confirmation("1a2b", Some("main")).is_none());
        assert!(CommitOp::Merge.confirmation("1a2b", Some("main")).unwrap().starts_with("Merge 1a2b into main?"));
        assert!(CommitOp::Rebase.confirmation("1a2b", None).unwrap().starts_with("Rebase the checked-out commit onto 1a2b?"));
        assert!(CommitOp::NewTag { name: "v1".into(), message: String::new() }.confirmation("1a2b", None).is_none());
        assert!(!CommitOp::NewTag { name: "v1".into(), message: String::new() }.moves_head());
        assert!(CommitOp::NewBranch { name: "x".into(), checkout: true }.moves_head());
    }

    #[test]
    fn names() {
        for good in ["feature/login", "v1.2.0", "fix-42", "user/a.b"] {
            assert_eq!(check_name(good), Ok(()), "{good}");
        }
        for bad in ["", "has space", "a..b", "-x", "x/", "x.", "a//b", "x.lock", "a/.b", "a~1", "a^", "a:b", "@", "a@{1}"] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
    }

    fn head(dir: &Path) -> String {
        git(dir, &["rev-parse", "HEAD"]).trim().to_string()
    }

    fn commit(dir: &Path, file: &str, text: &str, message: &str) -> ObjectId {
        std::fs::write(dir.join(file), text).unwrap();
        git(dir, &["add", file]);
        git(dir, &["commit", "-q", "-m", message]);
        id(&head(dir))
    }

    /// Every operation against a real repository.
    #[test]
    fn runs_each_operation() {
        let (_tmp, dir) = temp_repo();
        let dir = dir.as_path();
        let first = commit(dir, "a.txt", "one\n", "first");
        let second = commit(dir, "b.txt", "two\n", "second");

        run(dir, &CommitOp::NewTag { name: "v1".into(), message: String::new() }, first, false).unwrap();
        assert_eq!(git(dir, &["rev-parse", "v1"]).trim(), first.to_string());
        assert_eq!(git(dir, &["cat-file", "-t", "v1"]).trim(), "commit", "lightweight");
        run(dir, &CommitOp::NewTag { name: "v2".into(), message: "The second release\n".into() }, second, false).unwrap();
        assert_eq!(git(dir, &["cat-file", "-t", "v2"]).trim(), "tag", "annotated");
        assert_eq!(git(dir, &["rev-parse", "v2^{commit}"]).trim(), second.to_string());
        assert_eq!(git(dir, &["tag", "-l", "--format=%(contents)", "v2"]).trim(), "The second release");
        run(dir, &CommitOp::NewBranch { name: "old".into(), checkout: false }, first, false).unwrap();
        assert_eq!(git(dir, &["rev-parse", "old"]).trim(), first.to_string());
        assert!(run(dir, &CommitOp::NewBranch { name: "old".into(), checkout: false }, first, false).is_err(), "exists");

        // Revert the second commit: b.txt goes away in a new commit.
        run(dir, &CommitOp::Revert, second, false).unwrap();
        assert!(!dir.join("b.txt").exists());
        // Cherry-pick it back onto a branch made at the first commit.
        run(dir, &CommitOp::NewBranch { name: "pick".into(), checkout: true }, first, false).unwrap();
        assert_eq!(git(dir, &["branch", "--show-current"]).trim(), "pick");
        run(dir, &CommitOp::CherryPick, second, false).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("b.txt")).unwrap(), "two\n");

        // Resets on main: soft keeps the change staged, hard drops it.
        git(dir, &["switch", "-q", "main"]);
        run(dir, &CommitOp::Reset(ResetMode::Soft), second, false).unwrap();
        assert_eq!(head(dir), second.to_string());
        assert!(git(dir, &["status", "--porcelain"]).contains("D  b.txt"), "revert's change kept, staged");
        run(dir, &CommitOp::Reset(ResetMode::Hard), first, false).unwrap();
        assert_eq!(head(dir), first.to_string());
        assert_eq!(git(dir, &["status", "--porcelain"]).trim(), "");

        // Undo takes the last commit only, and keeps its changes staged.
        let third = commit(dir, "c.txt", "three\n", "third");
        assert!(run(dir, &CommitOp::Undo, first, false).is_err());
        assert_eq!(head(dir), third.to_string());
        run(dir, &CommitOp::Undo, third, false).unwrap();
        assert_eq!(head(dir), first.to_string());
        assert_eq!(git(dir, &["status", "--porcelain"]).trim(), "A  c.txt");
        git(dir, &["reset", "-q", "--hard"]);

        run(dir, &CommitOp::Checkout, second, false).unwrap();
        assert_eq!(git(dir, &["branch", "--show-current"]).trim(), "", "detached");
        assert_eq!(head(dir), second.to_string());
    }
}
