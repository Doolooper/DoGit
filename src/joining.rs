//! Merging a branch or tag into the branch that is checked out, or rebasing
//! that branch onto one: how far apart they are, what is asked first, the
//! git command, and whether it stopped on conflicts (Changes takes it from
//! there). UI-free.

use std::path::Path;

use anyhow::{Result, bail};

use crate::conflicts;
use crate::worktree::run_git;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Merge,
    Rebase,
}

/// A merge or rebase, before it runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Joining {
    pub way: Way,
    /// As shown: "feature", "origin/main", "v1.0".
    pub name: String,
    /// The branch checked out; `None` on a detached HEAD.
    current: Option<String>,
    /// Commits HEAD has that `name` has not, and the other way round.
    pub ours: u32,
    pub theirs: u32,
    /// The current branch follows a remote branch.
    follows: bool,
    /// A merge commit even where HEAD could move up (`--no-ff`).
    pub no_ff: bool,
}

/// How it went, when git did not refuse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Joined {
    Done,
    /// It stopped on conflicts: the merge or rebase is in progress.
    Stopped,
}

fn plural(n: u32, one: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") }
}

impl Joining {
    /// How `name` (a branch or tag as git knows it, which names the merge
    /// commit after it: "Merge branch 'topic'") and HEAD stand.
    pub fn read(repo: &Path, way: Way, name: &str) -> Result<Self> {
        let current = run_git(repo, &["symbolic-ref", "--short", "-q", "HEAD"], None).ok().map(|out| out.trim().to_string()).filter(|name| !name.is_empty());
        let counts = run_git(repo, &["rev-list", "--left-right", "--count", &format!("HEAD...{name}")], None)?;
        let mut counts = counts.split_whitespace().map(|n| n.parse::<u32>().unwrap_or(0));
        let (ours, theirs) = (counts.next().unwrap_or(0), counts.next().unwrap_or(0));
        let follows = current.is_some() && run_git(repo, &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{upstream}"], None).is_ok();
        let joining = Self { way, name: name.to_string(), current, ours, theirs, follows, no_ff: false };
        if theirs == 0 {
            let here = joining.here(true);
            match way {
                Way::Merge => bail!("{here} has every commit of {name} already: there is nothing to merge."),
                Way::Rebase => bail!("{here} is on top of {name} already: there is nothing to rebase."),
            }
        }
        Ok(joining)
    }

    /// The branch checked out, or what stands for it; `start` of a sentence.
    fn here(&self, start: bool) -> String {
        let detached = if start { "The checked-out commit" } else { "the checked-out commit" };
        self.current.clone().unwrap_or_else(|| detached.into())
    }

    pub fn title(&self) -> String {
        match self.way {
            Way::Merge => format!("Merge {}", self.name),
            Way::Rebase => format!("Rebase onto {}", self.name),
        }
    }

    pub fn yes(&self) -> String {
        match self.way {
            Way::Merge => "Merge".into(),
            Way::Rebase => "Rebase".into(),
        }
    }

    /// HEAD could move up to it, with no merge commit: a choice to offer.
    pub fn can_fast_forward(&self) -> bool {
        self.way == Way::Merge && self.ours == 0
    }

    pub fn question(&self) -> String {
        let (name, here, start, theirs) = (&self.name, self.here(false), self.here(true), plural(self.theirs, "commit"));
        match self.way {
            Way::Merge if self.ours == 0 => format!("Merge {name} into {here}? {start} has no commits of its own since they parted, so it can move up to the {theirs} of {name}."),
            Way::Merge => format!("Merge the {theirs} of {name} into {here}? A merge commit joins the two; if both change the same lines, it stops for you to resolve them in Changes."),
            Way::Rebase if self.ours == 0 => format!("Rebase {here} onto {name}? {start} has no commits of its own since they parted: it moves up to the {theirs} of {name}."),
            Way::Rebase => format!(
                "Rebase {here} onto {name}? Its {} that {name} has not are made again on top of the {theirs} of {name}, one at a time; if one changes the same lines, it stops for you to resolve them in Changes.",
                plural(self.ours, "commit")
            ),
        }
    }

    /// Something to know before saying yes.
    pub fn warning(&self) -> Option<String> {
        let here = self.here(false);
        (self.way == Way::Rebase && self.ours > 0 && self.follows)
            .then(|| format!("They get new hashes: if they were pushed already, pushing {here} then has to replace them (DoGit offers that)."))
    }

    /// The git command line, after `git`.
    pub fn args(&self) -> Vec<String> {
        let mut args: Vec<String> = match self.way {
            Way::Merge => vec!["merge".into(), "--no-edit".into()],
            Way::Rebase => vec!["rebase".into()],
        };
        if self.way == Way::Merge && self.no_ff {
            args.push("--no-ff".into());
        }
        args.push(self.name.clone());
        args
    }

    pub fn running(&self) -> &'static str {
        match self.way {
            Way::Merge => "Merging…",
            Way::Rebase => "Rebasing…",
        }
    }

    pub fn done(&self) -> String {
        match self.way {
            Way::Merge => format!("Merged {} into {}", self.name, self.here(false)),
            Way::Rebase => format!("Rebased {} onto {}", self.here(true), self.name),
        }
    }

    /// Git's error, unless it stopped on conflicts and left the merge or
    /// rebase in progress.
    pub fn run(&self, repo: &Path) -> Result<Joined> {
        let args = self.args();
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        match run_git(repo, &args, None) {
            Ok(_) => Ok(Joined::Done),
            Err(error) => {
                let stopped = gix::open(repo).ok().and_then(|repo| conflicts::in_progress(&repo)).is_some();
                if stopped { Ok(Joined::Stopped) } else { Err(error) }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::tests_support::{git, temp_repo};

    /// main and topic part after "base"; `ours` and `theirs` commits on each,
    /// each changing its own file, or the same one with `clash`.
    fn parted(ours: u32, theirs: u32, clash: bool) -> (crate::worktree::tests_support::TempDir, std::path::PathBuf) {
        let (tmp, repo) = temp_repo();
        let commit = |file: &str, text: &str| {
            std::fs::write(repo.join(file), text).unwrap();
            git(&repo, &["add", "-A"]);
            git(&repo, &["commit", "-q", "-m", text]);
        };
        commit("base.txt", "base");
        git(&repo, &["switch", "-q", "-c", "topic"]);
        for i in 0..theirs {
            commit(if clash { "base.txt" } else { "theirs.txt" }, &format!("theirs {i}"));
        }
        git(&repo, &["switch", "-q", "main"]);
        for i in 0..ours {
            commit(if clash { "base.txt" } else { "ours.txt" }, &format!("ours {i}"));
        }
        (tmp, repo)
    }

    #[test]
    fn counts_and_asks() {
        let (_tmp, repo) = parted(2, 3, false);
        let merge = Joining::read(&repo, Way::Merge, "topic").unwrap();
        assert_eq!((merge.ours, merge.theirs, merge.can_fast_forward()), (2, 3, false));
        assert_eq!(merge.title(), "Merge topic");
        assert!(merge.question().starts_with("Merge the 3 commits of topic into main? A merge commit"), "{}", merge.question());
        let rebase = Joining::read(&repo, Way::Rebase, "topic").unwrap();
        assert!(rebase.question().starts_with("Rebase main onto topic? Its 2 commits that topic has not"), "{}", rebase.question());
        // No upstream: nothing was pushed.
        assert_eq!(rebase.warning(), None);
        assert_eq!(rebase.args(), ["rebase", "topic"]);
        // Nothing to bring in.
        let error = Joining::read(&repo, Way::Merge, "main").unwrap_err();
        assert_eq!(error.to_string(), "main has every commit of main already: there is nothing to merge.");
        git(&repo, &["switch", "-q", "--detach", "topic~1"]);
        let detached = Joining::read(&repo, Way::Rebase, "topic").unwrap();
        assert!(detached.question().starts_with("Rebase the checked-out commit onto topic? The checked-out commit has no commits"), "{}", detached.question());
    }

    #[test]
    fn merges_with_a_merge_commit_or_by_moving_up() {
        let (_tmp, repo) = parted(0, 2, false);
        let mut merge = Joining::read(&repo, Way::Merge, "topic").unwrap();
        assert!(merge.can_fast_forward());
        merge.no_ff = true;
        assert_eq!(merge.args(), ["merge", "--no-edit", "--no-ff", "topic"]);
        assert_eq!(merge.run(&repo).unwrap(), Joined::Done);
        assert_eq!(git(&repo, &["log", "-1", "--format=%s"]).trim(), "Merge branch 'topic'");
        let (_tmp, repo) = parted(0, 2, false);
        Joining::read(&repo, Way::Merge, "topic").unwrap().run(&repo).unwrap();
        assert_eq!(git(&repo, &["rev-parse", "main"]), git(&repo, &["rev-parse", "topic"]));
        assert_eq!(merge.done(), "Merged topic into main");
    }

    #[test]
    fn rebases_and_stops_on_conflicts() {
        let (_tmp, repo) = parted(2, 1, false);
        let rebase = Joining::read(&repo, Way::Rebase, "topic").unwrap();
        assert_eq!(rebase.run(&repo).unwrap(), Joined::Done);
        assert_eq!(git(&repo, &["rev-list", "--count", "topic..main"]).trim(), "2");
        assert_eq!(git(&repo, &["rev-list", "--count", "main..topic"]).trim(), "0");
        assert_eq!(rebase.done(), "Rebased main onto topic");

        for way in [Way::Merge, Way::Rebase] {
            let (_tmp, repo) = parted(1, 1, true);
            let joining = Joining::read(&repo, way, "topic").unwrap();
            assert_eq!(joining.run(&repo).unwrap(), Joined::Stopped, "{way:?}");
            let kind = conflicts::in_progress(&gix::open(&repo).unwrap()).unwrap().kind;
            assert_eq!(kind, if way == Way::Merge { conflicts::OpKind::Merge } else { conflicts::OpKind::Rebase });
        }
        // Refused, and nothing in progress: git's reason.
        let (_tmp, repo) = parted(1, 1, true);
        std::fs::write(repo.join("base.txt"), "changed here").unwrap();
        let joining = Joining::read(&repo, Way::Rebase, "topic").unwrap();
        assert!(joining.run(&repo).is_err());
    }

    #[test]
    fn a_rebase_of_a_branch_that_follows_one_warns() {
        let (_tmp, repo) = parted(1, 1, false);
        git(&repo, &["branch", "-q", "--set-upstream-to=topic"]);
        let rebase = Joining::read(&repo, Way::Rebase, "topic").unwrap();
        assert!(rebase.warning().unwrap().starts_with("They get new hashes"));
    }
}
