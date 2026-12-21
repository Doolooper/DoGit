//! Bisect: finding the commit that broke something by marking commits good
//! or bad, while git checks out the one halfway between each time. The
//! state is read from the repository (`BISECT_START`, `refs/bisect/*`), what
//! is left to test from the loaded history, and the marks go through
//! `git bisect`. No UI code here.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::Result;
use gix::ObjectId;

use crate::git::CommitInfo;
use crate::worktree::run_git;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Good,
    Bad,
    Skip,
}

impl Mark {
    /// git's word for it.
    pub fn word(self) -> &'static str {
        match self {
            Mark::Good => "good",
            Mark::Bad => "bad",
            Mark::Skip => "skip",
        }
    }
}

/// A bisect in progress.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// The commit marked bad last (git keeps one).
    pub bad: Option<ObjectId>,
    pub good: Vec<ObjectId>,
    pub skipped: Vec<ObjectId>,
    /// What was checked out when it began, where Stop goes back to.
    pub start: String,
}

impl State {
    /// Each marked commit with its mark, for the history's badges.
    pub fn marks(&self) -> impl Iterator<Item = (ObjectId, Mark)> + '_ {
        self.bad.map(|id| (id, Mark::Bad)).into_iter().chain(self.good.iter().map(|id| (*id, Mark::Good))).chain(self.skipped.iter().map(|id| (*id, Mark::Skip)))
    }
}

/// The bisect in progress in `repo`, if there is one.
pub fn read(repo: &gix::Repository) -> Option<State> {
    let start = std::fs::read_to_string(repo.git_dir().join("BISECT_START")).ok()?;
    let mut state = State { start: start.trim().to_string(), ..State::default() };
    if let Ok(refs) = repo.references()
        && let Ok(bisect) = refs.prefixed("refs/bisect/")
    {
        for mut reference in bisect.filter_map(Result::ok) {
            let name = reference.name().as_bstr().to_string();
            let Ok(id) = reference.peel_to_id() else { continue };
            let id = id.detach();
            match name.strip_prefix("refs/bisect/") {
                Some("bad") => state.bad = Some(id),
                Some(rest) if rest.starts_with("good-") => state.good.push(id),
                Some(rest) if rest.starts_with("skip-") => state.skipped.push(id),
                _ => {}
            }
        }
    }
    state.good.sort();
    state.skipped.sort();
    Some(state)
}

/// How far a bisect is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Progress {
    /// A bad commit is still to be marked (the current one, usually).
    NeedsBad,
    /// A good one is still to be marked: one from before it broke.
    NeedsGood,
    /// So many commits may be the first bad one, found in about so many more marks.
    Testing { left: usize, steps: u32 },
    /// The first bad commit.
    Found(ObjectId),
    /// Only commits that were skipped are left; one of them, or the bad one, is it.
    OnlySkipped(usize),
    /// The marked commits are not in the loaded history.
    Unknown,
}

/// What is left to test: the commits the bad one has and no good one has,
/// as `git bisect` counts them, from the loaded history.
pub fn progress(state: &State, commits: &[CommitInfo], index_of: &HashMap<ObjectId, usize>) -> Progress {
    let Some(bad) = state.bad else { return Progress::NeedsBad };
    if state.good.is_empty() {
        return Progress::NeedsGood;
    }
    let Some(&bad) = index_of.get(&bad) else { return Progress::Unknown };
    let walk = |from: &mut Vec<usize>, stop: &HashSet<usize>| {
        let mut seen: HashSet<usize> = HashSet::new();
        while let Some(i) = from.pop() {
            if stop.contains(&i) || !seen.insert(i) {
                continue;
            }
            from.extend(commits[i].parents.iter().filter_map(|parent| index_of.get(parent)).copied());
        }
        seen
    };
    let good = walk(&mut state.good.iter().filter_map(|id| index_of.get(id)).copied().collect(), &HashSet::new());
    let candidates = walk(&mut vec![bad], &good);
    let skipped: HashSet<usize> = state.skipped.iter().filter_map(|id| index_of.get(id)).copied().collect();
    // The bad one is not tested again; the others are left.
    let left = candidates.iter().filter(|i| **i != bad && !skipped.contains(i)).count();
    let skipped_left = candidates.iter().filter(|i| skipped.contains(i)).count();
    match (left, skipped_left) {
        (0, 0) => Progress::Found(commits[bad].id),
        (0, n) => Progress::OnlySkipped(n),
        (n, _) => Progress::Testing { left: n, steps: (n + 1).next_power_of_two().trailing_zeros() },
    }
}

/// Mark `id`; the first mark begins the bisect. Git then checks out the next
/// commit to test, once there is a bad and a good one.
pub fn mark(repo: &Path, mark: Mark, id: ObjectId) -> Result<()> {
    if gix::open(repo).ok().and_then(|repo| read(&repo)).is_none() {
        run_git(repo, &["bisect", "start"], None)?;
    }
    match run_git(repo, &["bisect", mark.word(), &id.to_string()], None) {
        // The mark is kept; the bar says what is left.
        Err(error) if format!("{error:#}").contains("only 'skip'ped commits left") => Ok(()),
        result => result.map(drop),
    }
}

/// End it, back on what was checked out when it began.
pub fn stop(repo: &Path) -> Result<()> {
    run_git(repo, &["bisect", "reset"], None).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::load;
    use crate::worktree::tests_support::{git, temp_repo};

    fn head(repo: &Path) -> ObjectId {
        ObjectId::from_hex(git(repo, &["rev-parse", "HEAD"]).trim().as_bytes()).unwrap()
    }

    fn at(repo: &Path, rev: &str) -> ObjectId {
        ObjectId::from_hex(git(repo, &["rev-parse", rev]).trim().as_bytes()).unwrap()
    }

    fn now(repo: &Path) -> (Option<State>, Progress) {
        let data = load(repo).unwrap();
        let state = read(&gix::open(repo).unwrap());
        let progress = state.as_ref().map_or(Progress::Unknown, |state| progress(state, &data.commits, &data.index_of));
        (state, progress)
    }

    #[test]
    fn finds_the_first_bad_commit() {
        let (_tmp, repo) = temp_repo();
        // Eight commits; the fifth breaks it.
        for n in 1..=8 {
            std::fs::write(repo.join("n.txt"), format!("{n}\n")).unwrap();
            git(&repo, &["add", "n.txt"]);
            git(&repo, &["commit", "-q", "-m", &format!("c{n}")]);
        }
        let first = at(&repo, "HEAD~7");
        let broken = at(&repo, "HEAD~3");
        assert_eq!(now(&repo).0, None);

        mark(&repo, Mark::Bad, head(&repo)).unwrap();
        let (state, progress) = now(&repo);
        assert_eq!(state.as_ref().map(|s| s.start.as_str()), Some("main"));
        assert_eq!(progress, Progress::NeedsGood);
        mark(&repo, Mark::Good, first).unwrap();
        assert_eq!(now(&repo).1, Progress::Testing { left: 6, steps: 3 });
        // Mark what git checks out until it is found: bad from the fifth on.
        let mut marks = 0;
        loop {
            let (state, progress) = now(&repo);
            if let Progress::Found(id) = progress {
                assert_eq!(id, broken);
                assert!(state.unwrap().marks().any(|mark| mark == (broken, Mark::Bad)));
                break;
            }
            let tested = head(&repo);
            let n: u32 = std::fs::read_to_string(repo.join("n.txt")).unwrap().trim().parse().unwrap();
            mark(&repo, if n >= 5 { Mark::Bad } else { Mark::Good }, tested).unwrap();
            marks += 1;
            assert!(marks < 5, "about three steps");
        }
        stop(&repo).unwrap();
        assert_eq!(now(&repo).0, None);
        assert_eq!(git(&repo, &["branch", "--show-current"]).trim(), "main");
    }

    #[test]
    fn says_when_only_skipped_commits_are_left() {
        let (_tmp, repo) = temp_repo();
        for n in 1..=3 {
            std::fs::write(repo.join("n.txt"), format!("{n}\n")).unwrap();
            git(&repo, &["add", "n.txt"]);
            git(&repo, &["commit", "-q", "-m", &format!("c{n}")]);
        }
        mark(&repo, Mark::Bad, head(&repo)).unwrap();
        mark(&repo, Mark::Good, at(&repo, "HEAD~2")).unwrap();
        mark(&repo, Mark::Skip, head(&repo)).unwrap();
        assert_eq!(now(&repo).1, Progress::OnlySkipped(1));
    }
}
