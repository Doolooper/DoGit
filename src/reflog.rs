//! Where HEAD has been: its reflog, newest first, to undo a reset, rebase,
//! amend or checkout by going back to a commit it was at, or to keep that
//! commit on a new branch. UI-free.

use std::path::Path;

use anyhow::{Context, Result};
use gix::ObjectId;

use crate::worktree::run_git;

/// The most entries read: git keeps 90 days of them by default.
pub const MOST: usize = 500;

/// One move of HEAD.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// `HEAD@{n}`.
    pub index: usize,
    /// Where HEAD went.
    pub id: ObjectId,
    /// What moved it: "commit", "reset", "rebase (finish)", "checkout".
    pub what: String,
    /// The rest of git's message: "moving to HEAD~1", a commit's summary.
    pub about: String,
    /// The summary of the commit it went to; `None` if git has dropped it.
    pub summary: Option<String>,
    pub time_seconds: i64,
    pub time_offset: i32,
}

impl Entry {
    pub fn short(&self) -> String {
        self.id.to_hex_with_len(8).to_string()
    }
}

/// HEAD's reflog, newest first, at most `MOST` entries; empty without one.
pub fn read(repo: &gix::Repository) -> Result<Vec<Entry>> {
    let Some(head) = repo.try_find_reference("HEAD")? else {
        return Ok(Vec::new());
    };
    let mut log = head.log_iter();
    let Some(lines) = log.rev()? else {
        return Ok(Vec::new());
    };
    let mut entries = Vec::new();
    for (index, line) in lines.take(MOST).enumerate() {
        let line = line.context("reading HEAD's reflog")?;
        // A ref that was deleted: nothing to go back to.
        if line.new_oid.is_null() {
            continue;
        }
        let (what, about) = split(&line.message.to_string());
        let summary = repo.find_commit(line.new_oid).ok().and_then(|commit| Some(commit.message().ok()?.summary().to_string()));
        let time = line.signature.time;
        entries.push(Entry { index, id: line.new_oid, what, about, summary, time_seconds: time.seconds, time_offset: time.offset });
    }
    Ok(entries)
}

/// "reset: moving to HEAD~1" into "reset" and "moving to HEAD~1".
fn split(message: &str) -> (String, String) {
    match message.split_once(": ") {
        Some((what, about)) => (what.trim().to_string(), about.trim().to_string()),
        None => (message.trim().to_string(), String::new()),
    }
}

/// What is asked before going back to `entry`.
pub fn reset_question(entry: &Entry, branch: Option<&str>) -> String {
    let what = match branch {
        Some(branch) => format!("Move {branch} to {}", entry.short()),
        None => format!("Move HEAD to {}", entry.short()),
    };
    format!(
        "{what}, where HEAD was at HEAD@{{{}}} ({}), with git reset --keep. Commits left behind stay here, to come back to; uncommitted changes are kept, and git refuses if they are in the way.",
        entry.index, entry.what
    )
}

/// Go back to `id` (`git reset --keep`): uncommitted changes stay, and git
/// refuses where they would be lost.
pub fn reset_to(repo: &Path, id: ObjectId) -> Result<()> {
    run_git(repo, &["reset", "--keep", &id.to_string()], None).map(drop)
}

/// A new branch at `id`, not checked out: keeps a commit that no branch has.
pub fn branch_at(repo: &Path, name: &str, id: ObjectId) -> Result<()> {
    run_git(repo, &["branch", "--", name, &id.to_string()], None).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::tests_support::{git, temp_repo};

    fn commit(repo: &Path, text: &str) {
        std::fs::write(repo.join("a.txt"), text).unwrap();
        git(repo, &["add", "."]);
        git(repo, &["commit", "-q", "-m", text]);
    }

    fn rev(repo: &Path, rev: &str) -> ObjectId {
        git(repo, &["rev-parse", rev]).trim().parse().unwrap()
    }

    #[test]
    fn splits_git_messages() {
        assert_eq!(split("reset: moving to HEAD~1"), ("reset".into(), "moving to HEAD~1".into()));
        assert_eq!(split("rebase (finish): returning to refs/heads/main"), ("rebase (finish)".into(), "returning to refs/heads/main".into()));
        assert_eq!(split("commit (amend): a: b"), ("commit (amend)".into(), "a: b".into()));
        assert_eq!(split("clone"), ("clone".into(), String::new()));
    }

    #[test]
    fn reads_where_head_was_and_goes_back() {
        let (_tmp, repo) = temp_repo();
        commit(&repo, "one");
        commit(&repo, "two");
        let two = rev(&repo, "HEAD");
        git(&repo, &["reset", "-q", "--hard", "HEAD~1"]);
        let handle = gix::open(&repo).unwrap();
        let entries = read(&handle).unwrap();
        let shown: Vec<_> = entries.iter().map(|e| (e.index, e.what.as_str(), e.summary.as_deref().unwrap_or("?"))).collect();
        assert_eq!(shown, [(0, "reset", "one"), (1, "commit", "two"), (2, "commit (initial)", "one")]);
        assert_eq!(entries[0].about, "moving to HEAD~1");
        assert_eq!(entries[1].id, two);
        assert!(reset_question(&entries[1], Some("main")).starts_with(&format!("Move main to {}, where HEAD was at HEAD@{{1}} (commit)", entries[1].short())));

        // Back to "two"; a change in another file stays.
        std::fs::write(repo.join("b.txt"), "mine").unwrap();
        git(&repo, &["add", "b.txt"]);
        reset_to(&repo, two).unwrap();
        assert_eq!(rev(&repo, "main"), two);
        assert_eq!(std::fs::read_to_string(repo.join("b.txt")).unwrap(), "mine");
        // Refused where an uncommitted change would be lost.
        std::fs::write(repo.join("a.txt"), "changed").unwrap();
        assert!(reset_to(&repo, rev(&repo, "HEAD~1")).is_err());
        assert_eq!(rev(&repo, "main"), two);

        // A branch keeps a commit that none has.
        git(&repo, &["checkout", "-q", "--", "a.txt"]);
        git(&repo, &["reset", "-q", "--hard", "HEAD~1"]);
        branch_at(&repo, "kept", two).unwrap();
        assert_eq!(rev(&repo, "kept"), two);
        assert_eq!(rev(&repo, "main"), rev(&repo, "kept~1"));
    }
}
