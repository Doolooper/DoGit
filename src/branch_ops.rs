//! Deleting a branch or tag, and renaming a branch: what is asked first, the
//! checks of a new name, and the git commands. Only in this repository; those
//! on a remote stay. No UI code here.

use std::path::Path;

use anyhow::{Result, bail};

use crate::branches::{BranchRef, Catalog};
use crate::commit_ops::check_name;
use crate::git::RefKind;
use crate::worktree::{has_head, run_git};

/// A branch or tag to delete, and what goes with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deletion {
    pub kind: RefKind,
    pub name: String,
    upstream: Option<String>,
    /// What it points at. If that changes before it is deleted, it stays.
    id: String,
    /// Commits that no other branch or tag has.
    only_here: u32,
}

fn word(kind: RefKind) -> &'static str {
    if kind == RefKind::Tag { "tag" } else { "branch" }
}

fn full_name(kind: RefKind, name: &str) -> String {
    format!("refs/{}/{name}", if kind == RefKind::Tag { "tags" } else { "heads" })
}

/// Branches of a remote are not ours to delete here, and git keeps the one
/// that is checked out.
pub fn can_delete(branch: &BranchRef) -> bool {
    matches!(branch.kind, RefKind::Local | RefKind::Tag) && !branch.is_head
}

pub fn can_rename(branch: &BranchRef) -> bool {
    branch.kind == RefKind::Local
}

impl Deletion {
    pub fn read(repo: &Path, branch: &BranchRef) -> Result<Self> {
        let full = full_name(branch.kind, &branch.full);
        let id = run_git(repo, &["rev-parse", "--verify", &full], None)?.trim().to_string();
        // `--exclude` is for the next one of these only.
        let exclude = format!("--exclude={}", branch.full);
        let mut args = vec!["rev-list", "--count", &full, "--not", &exclude];
        args.extend(if branch.kind == RefKind::Tag { ["--tags", "--branches"] } else { ["--branches", "--tags"] });
        args.push("--remotes");
        if has_head(repo) {
            args.push("HEAD");
        }
        let only_here = run_git(repo, &args, None)?.trim().parse()?;
        Ok(Self { kind: branch.kind, name: branch.full.clone(), upstream: branch.upstream.clone(), id, only_here })
    }

    pub fn title(&self) -> String {
        format!("Delete {}", word(self.kind))
    }

    pub fn question(&self) -> String {
        let commits = match self.only_here {
            0 => "All its commits are on other branches or tags.".into(),
            1 => "1 commit is on no other branch or tag, and leaves the history with it.".into(),
            n => format!("{n} commits are on no other branch or tag, and leave the history with it."),
        };
        let remote = match (&self.upstream, self.kind) {
            (Some(upstream), _) => format!(" {upstream} on the remote stays."),
            (None, RefKind::Tag) => " If it was pushed, it stays on the remote.".into(),
            _ => String::new(),
        };
        format!("Delete the {} {}? {commits}{remote}", word(self.kind), self.name)
    }

    /// The question is about more than a name.
    pub fn loses_commits(&self) -> bool {
        self.only_here > 0
    }

    /// With where it was, as that is all it takes to make it again.
    pub fn done(&self) -> String {
        format!("Deleted {}; it was at {}", self.name, self.id.get(..10).unwrap_or(&self.id))
    }

    pub fn run(&self, repo: &Path) -> Result<()> {
        if run_git(repo, &["rev-parse", "--verify", &full_name(self.kind, &self.name)], None)?.trim() != self.id {
            bail!("{} points at another commit now; it was not deleted", self.name);
        }
        let (command, flag) = if self.kind == RefKind::Tag { ("tag", "-d") } else { ("branch", "-D") };
        run_git(repo, &[command, flag, "--", &self.name], None).map(drop)
    }
}

/// Rename a branch, also the one that is checked out.
pub fn rename(repo: &Path, from: &str, to: &str) -> Result<()> {
    run_git(repo, &["branch", "-m", "--", from, to], None).map(drop)
}

/// Why `from` cannot be renamed to this, if so. Git checks again.
pub fn check_rename(catalog: &Catalog, from: &str, to: &str) -> Result<(), String> {
    check_name(to)?;
    if to == from {
        return Err("That is its name now".into());
    }
    // A branch "a" and a branch "a/b" cannot both be there.
    let within = |outer: &str, inner: &str| inner.strip_prefix(outer).is_some_and(|rest| rest.starts_with('/'));
    for other in catalog.local_names() {
        if other == to {
            return Err(format!("There is a branch {to} already"));
        }
        if other != from && (within(other, to) || within(to, other)) {
            return Err(format!("Not beside the branch {other}: one name would be a folder of the other"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::load;
    use crate::worktree::tests_support::{TempDir, git, temp_repo};
    use std::path::PathBuf;

    /// main and v1 at the first commit; topic two further, with `mid` between
    /// them; far as main, following origin/far.
    fn branched() -> (TempDir, PathBuf) {
        let (tmp, repo) = temp_repo();
        let commit = |message: &str| git(&repo, &["commit", "-q", "--allow-empty", "-m", message]);
        commit("first");
        git(&repo, &["tag", "v1"]);
        git(&repo, &["remote", "add", "origin", "https://example.invalid/repo.git"]);
        git(&repo, &["update-ref", "refs/remotes/origin/far", "HEAD"]);
        git(&repo, &["branch", "-q", "--track", "far", "origin/far"]);
        git(&repo, &["switch", "-q", "-c", "topic"]);
        commit("second");
        git(&repo, &["tag", "mid"]);
        commit("third");
        git(&repo, &["switch", "-q", "main"]);
        (tmp, repo)
    }

    fn catalog(repo: &Path) -> Catalog {
        Catalog::new(&load(repo).unwrap())
    }

    fn find(repo: &Path, name: &str) -> BranchRef {
        catalog(repo).sections.into_iter().flat_map(|section| section.refs).find(|r| r.full == name).unwrap()
    }

    fn names(repo: &Path) -> String {
        git(repo, &["for-each-ref", "--format=%(refname:short)", "refs/heads", "refs/tags"]).trim().replace('\n', " ")
    }

    #[test]
    fn says_what_is_lost_with_a_branch() {
        let (_tmp, repo) = branched();
        let question = |name: &str| Deletion::read(&repo, &find(&repo, name)).unwrap().question();
        assert_eq!(question("topic"), "Delete the branch topic? 1 commit is on no other branch or tag, and leaves the history with it.");
        assert_eq!(question("far"), "Delete the branch far? All its commits are on other branches or tags. origin/far on the remote stays.");
        assert_eq!(question("mid"), "Delete the tag mid? All its commits are on other branches or tags. If it was pushed, it stays on the remote.");
        // A tag with the branch's name has its own commits.
        git(&repo, &["tag", "-d", "mid"]);
        assert!(question("topic").contains("2 commits are on no other"));
        git(&repo, &["tag", "topic", "topic"]);
        assert!(Deletion::read(&repo, &BranchRef { kind: RefKind::Tag, ..find(&repo, "topic") }).unwrap().question().contains("All its commits"));
        // A HEAD without a branch has them too.
        git(&repo, &["tag", "-d", "topic"]);
        git(&repo, &["switch", "-q", "--detach", "topic"]);
        assert!(!Deletion::read(&repo, &find(&repo, "topic")).unwrap().loses_commits());
    }

    #[test]
    fn deletes_branches_and_tags_that_did_not_move() {
        let (_tmp, repo) = branched();
        let read = |name: &str| Deletion::read(&repo, &find(&repo, name)).unwrap();
        let (topic, mid, far) = (read("topic"), read("mid"), read("far"));
        // Not merged, so `git branch -d` would refuse.
        topic.run(&repo).unwrap();
        assert!(topic.loses_commits() && topic.done().starts_with("Deleted topic; it was at "));
        mid.run(&repo).unwrap();
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "more"]);
        git(&repo, &["branch", "-q", "-f", "far", "main"]);
        assert!(far.run(&repo).unwrap_err().to_string().contains("another commit"));
        assert_eq!(names(&repo), "far main v1");
        assert!(!can_delete(&find(&repo, "main")) && !can_delete(&find(&repo, "origin/far")) && can_delete(&find(&repo, "far")));
    }

    #[test]
    fn renames_a_branch() {
        let (_tmp, repo) = branched();
        rename(&repo, "far", "near/by").unwrap();
        assert_eq!(git(&repo, &["config", "branch.near/by.merge"]).trim(), "refs/heads/far");
        rename(&repo, "main", "trunk").unwrap();
        assert_eq!(git(&repo, &["branch", "--show-current"]).trim(), "trunk");
        assert!(rename(&repo, "trunk", "topic").is_err());
        assert_eq!(names(&repo), "near/by topic trunk mid v1");

        let catalog = catalog(&repo);
        let problem = |from: &str, to: &str| check_rename(&catalog, from, to).err().unwrap_or_default();
        assert_eq!(problem("topic", "topic/new"), "");
        assert_eq!(problem("topic", "topic"), "That is its name now");
        assert_eq!(problem("topic", "trunk"), "There is a branch trunk already");
        assert!(problem("topic", "trunk/x").starts_with("Not beside the branch trunk"));
        assert!(problem("topic", "near").starts_with("Not beside the branch near/by"));
        assert!(problem("topic", "a b").starts_with("No spaces"));
    }
}
