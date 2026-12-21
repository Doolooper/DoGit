//! Deleting a branch or tag, also a branch on its remote, renaming a branch,
//! making one, pushing a branch or tag, and how far a branch is from its
//! upstream, with a fast-forward: what is asked first, the checks of
//! a new name, and the git commands. No UI code here.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::channel;

use anyhow::{Context as _, Result, anyhow, bail};
use gix::ObjectId;

use crate::branches::{BranchRef, Catalog};
use crate::commit_ops::check_name;
use crate::git::RefKind;
use crate::remote;
use crate::worktree::{has_head, run_git};

/// A branch or tag to delete, and what goes with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Deletion {
    pub kind: RefKind,
    /// As git knows it here: "topic", "origin/topic".
    pub name: String,
    /// The remote it is on and its name there.
    on: Option<(String, String)>,
    upstream: Option<String>,
    /// The local branches that follow it.
    followers: Vec<String>,
    /// What it points at. If that changes before it is deleted, it stays.
    id: String,
    /// Commits that no other branch or tag has.
    only_here: u32,
}

fn word(kind: RefKind) -> &'static str {
    if kind == RefKind::Tag { "tag" } else { "branch" }
}

fn full_name(kind: RefKind, name: &str) -> String {
    let folder = match kind {
        RefKind::Tag => "tags",
        RefKind::Remote => "remotes",
        RefKind::Local | RefKind::Head => "heads",
        RefKind::Bisect => "bisect",
    };
    format!("refs/{folder}/{name}")
}

/// Git keeps the branch that is checked out.
pub fn can_delete(branch: &BranchRef) -> bool {
    !branch.is_head
}

pub fn can_rename(branch: &BranchRef) -> bool {
    branch.kind == RefKind::Local
}

/// What an annotated tag says: who made it, when, and its message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagNote {
    pub tagger: String,
    /// `YYYY-MM-DD HH:MM` in the tagger's time zone; empty without a tagger.
    pub when: String,
    pub message: String,
}

/// The annotated tags of `repo`, by name. Lightweight tags, which have no
/// message, are left out. Read with gix: one small object a tag.
pub fn tag_notes(repo: &Path) -> Result<HashMap<String, TagNote>> {
    let repo = gix::open(repo)?;
    let refs = repo.references()?;
    let mut notes = HashMap::new();
    for reference in refs.tags()?.filter_map(Result::ok) {
        let Some(id) = reference.target().try_id().map(|id| id.to_owned()) else { continue };
        let Ok(object) = repo.find_object(id) else { continue };
        let Ok(tag) = object.try_into_tag() else { continue };
        let Ok(decoded) = tag.decode() else { continue };
        let message = decoded.message.to_string().trim_end().to_string();
        let (tagger, when) = match tag.tagger().ok().flatten() {
            Some(sig) => {
                let time = sig.time().unwrap_or_default();
                (sig.name.to_string().trim().to_string(), crate::git::format_time(time.seconds, time.offset))
            }
            None => (String::new(), String::new()),
        };
        notes.insert(reference.name().shorten().to_string(), TagNote { tagger, when, message });
    }
    Ok(notes)
}

/// How far each local branch that follows a remote branch is from it, as
/// last fetched: name to (ahead, behind). One `git for-each-ref`, 0.15 s
/// on Katimavik.
pub fn tracking(repo: &Path) -> Result<HashMap<String, (u32, u32)>> {
    let out = run_git(repo, &["for-each-ref", "--format=%(refname:lstrip=2)%00%(upstream:track,nobracket)", "refs/heads"], None)?;
    Ok(out.lines().filter_map(|line| line.split_once('\0')).map(|(name, track)| (name.to_string(), parse_track(track))).filter(|(_, counts)| *counts != (0, 0)).collect())
}

/// "ahead 2, behind 3", "behind 1", "gone" or "".
fn parse_track(track: &str) -> (u32, u32) {
    let mut counts = (0, 0);
    for part in track.split(", ") {
        match part.split_once(' ') {
            Some(("ahead", n)) => counts.0 = n.parse().unwrap_or(0),
            Some(("behind", n)) => counts.1 = n.parse().unwrap_or(0),
            _ => {}
        }
    }
    counts
}

/// A branch that is behind its upstream and has nothing of its own, other
/// than the one checked out (Pull is for that one).
pub fn can_fast_forward(branch: &BranchRef) -> bool {
    branch.kind == RefKind::Local && !branch.is_head && branch.behind > 0 && branch.ahead == 0 && branch.upstream.is_some()
}

/// Move `branch` up to its upstream as last fetched, without checking it
/// out (`git fetch . <upstream>:<branch>`, which refuses anything but a
/// fast-forward and the branch that is checked out, here or in a worktree).
pub fn fast_forward(repo: &Path, branch: &BranchRef) -> Result<()> {
    let Some(upstream) = &branch.upstream else { bail!("{} follows no remote branch", branch.full) };
    let refspec = format!("{}:{}", full_name(RefKind::Remote, upstream), full_name(RefKind::Local, &branch.full));
    run_git(repo, &["fetch", "--quiet", ".", &refspec], None).map(drop)
}

/// A local branch, checked out or not, or a tag.
pub fn can_push(branch: &BranchRef) -> bool {
    matches!(branch.kind, RefKind::Local | RefKind::Tag)
}

/// A branch or tag to push, and where to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pushing {
    pub kind: RefKind,
    pub name: String,
    remote: String,
    /// Its name there.
    there: String,
    /// A branch that follows nothing there: it follows what the push makes.
    follow: bool,
}

impl Pushing {
    /// A branch goes to the branch it follows; one that follows none, and a
    /// tag, to `origin` or else the first remote, under the same name.
    pub fn read(repo: &Path, branch: &BranchRef) -> Result<Self> {
        let mut remotes: Vec<String> = run_git(repo, &["remote"], None)?.lines().map(|line| line.trim().to_string()).filter(|name| !name.is_empty()).collect();
        remotes.sort_by(|a, b| (a != "origin", a).cmp(&(b != "origin", b)));
        let Some(first) = remotes.first().cloned() else { bail!("This repository has no remote to push to.") };
        let name = branch.full.clone();
        let upstream = if branch.kind == RefKind::Local {
            let format = "--format=%(upstream:remotename)%00%(upstream:remoteref)";
            let out = run_git(repo, &["for-each-ref", format, &full_name(RefKind::Local, &name)], None)?;
            let (remote, there) = out.trim_end_matches(['\r', '\n']).split_once('\0').unwrap_or_default();
            // One that follows another local branch has the remote ".".
            there.strip_prefix("refs/heads/").filter(|_| remotes.iter().any(|r| r == remote)).map(|there| (remote.to_string(), there.to_string()))
        } else {
            None
        };
        let follow = branch.kind == RefKind::Local && upstream.is_none();
        let (remote, there) = upstream.unwrap_or_else(|| (first, name.clone()));
        Ok(Self { kind: branch.kind, name, remote, there, follow })
    }

    pub fn title(&self) -> String {
        format!("Push {}", word(self.kind))
    }

    pub fn yes(&self) -> String {
        format!("Push to {}", self.remote)
    }

    pub fn question(&self) -> String {
        let (name, remote, there) = (&self.name, &self.remote, &self.there);
        match self.kind {
            RefKind::Tag => format!("Push the tag {name} to {remote}? Git refuses if {remote} has a tag {name} at another commit."),
            _ if self.follow => format!("Push the branch {name} to {remote}? It makes {name} there, and {name} follows it from then on."),
            _ => format!("Push the branch {name} to {there} on {remote}, which it follows? Git refuses if {there} has commits that {name} does not have."),
        }
    }

    pub fn done(&self) -> String {
        let there = if self.there == self.name { String::new() } else { format!(" as {}", self.there) };
        format!("Pushed {}{there} to {}", self.name, self.remote)
    }

    /// Setting `cancel` stops git, for a remote that does not answer.
    pub fn run(&self, repo: &Path, cancel: &Arc<AtomicBool>) -> Result<()> {
        let kind = if self.kind == RefKind::Tag { RefKind::Tag } else { RefKind::Local };
        let refspec = format!("{}:{}", full_name(kind, &self.name), full_name(kind, &self.there));
        let mut args = vec!["push"];
        if self.follow {
            args.push("--set-upstream");
        }
        args.extend([self.remote.as_str(), &refspec]);
        remote::run_streaming(repo, &args, &channel().0, cancel).map(drop).map_err(|error| {
            if error.to_string() == "cancelled" { anyhow!("Cancelled. Fetch to see whether it reached {}.", self.remote) } else { error }
        })
    }
}

impl Deletion {
    pub fn read(repo: &Path, branch: &BranchRef) -> Result<Self> {
        let full = full_name(branch.kind, &branch.full);
        let id = run_git(repo, &["rev-parse", "--verify", &full], None)?.trim().to_string();
        let on = (branch.kind == RefKind::Remote).then(|| {
            let remote = branch.full.strip_suffix(&branch.short).unwrap_or_default().trim_end_matches('/');
            (remote.to_string(), branch.short.clone())
        });
        // `--exclude` is for the next `--branches`, `--tags` or `--remotes` only.
        let mut excluded = vec![format!("--exclude={}", branch.full)];
        // The remote's HEAD may be this branch by another name.
        excluded.extend(on.iter().map(|(remote, _)| format!("--exclude={remote}/HEAD")));
        let mut args = vec!["rev-list", "--count", &full, "--not"];
        args.extend(excluded.iter().map(String::as_str));
        args.extend(match branch.kind {
            RefKind::Tag | RefKind::Bisect => ["--tags", "--branches", "--remotes"],
            RefKind::Remote => ["--remotes", "--branches", "--tags"],
            RefKind::Local | RefKind::Head => ["--branches", "--tags", "--remotes"],
        });
        if has_head(repo) {
            args.push("HEAD");
        }
        let only_here = run_git(repo, &args, None)?.trim().parse()?;
        // The upstream may have been deleted: the branch is still set to follow it.
        let upstream = branch.upstream.clone().filter(|upstream| {
            run_git(repo, &["for-each-ref", "--count=1", &full_name(RefKind::Remote, upstream)], None).is_ok_and(|out| !out.trim().is_empty())
        });
        let followers = if on.is_some() {
            let pairs = run_git(repo, &["for-each-ref", "--format=%(upstream) %(refname:short)", "refs/heads"], None)?;
            pairs.lines().filter_map(|line| line.split_once(' ')).filter(|(upstream, _)| *upstream == full).map(|(_, name)| name.to_string()).collect()
        } else {
            Vec::new()
        };
        Ok(Self { kind: branch.kind, name: branch.full.clone(), on, upstream, followers, id, only_here })
    }

    /// The section of the branch window it is in.
    pub fn section(&self) -> String {
        match (&self.on, self.kind) {
            (Some((remote, _)), _) => format!("remote:{remote}"),
            (None, RefKind::Tag) => "tags".into(),
            _ => "local".into(),
        }
    }

    pub fn is_on_remote(&self) -> bool {
        self.on.is_some()
    }

    pub fn title(&self) -> String {
        match &self.on {
            Some((remote, _)) => format!("Delete branch on {remote}"),
            None => format!("Delete {}", word(self.kind)),
        }
    }

    /// The button that does it.
    pub fn yes(&self) -> String {
        self.on.as_ref().map_or("Delete".into(), |(remote, _)| format!("Delete on {remote}"))
    }

    pub fn question(&self) -> String {
        let commits = match self.only_here {
            0 => "All its commits are on other branches or tags.".into(),
            1 => "1 commit is on no other branch or tag, and leaves the history with it.".into(),
            n => format!("{n} commits are on no other branch or tag, and leave the history with it."),
        };
        if let Some((remote, branch)) = &self.on {
            let followers = match self.followers.as_slice() {
                [] => String::new(),
                [one] => format!(" Your branch {one}, which follows it, stays."),
                more => format!(" Your branches {}, which follow it, stay.", more.join(", ")),
            };
            return format!(
                "Delete the branch {branch} on {remote}? It is deleted there for everyone, not only here. {commits}{followers} If {branch} has changed on {remote} since the last fetch, nothing is deleted."
            );
        }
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
        let name = self.on.as_ref().map_or(self.name.clone(), |(remote, branch)| format!("{branch} on {remote}"));
        format!("Deleted {name}; it was at {}", self.id.get(..10).unwrap_or(&self.id))
    }

    /// Setting `cancel` stops git, for a remote that does not answer.
    pub fn run(&self, repo: &Path, cancel: &Arc<AtomicBool>) -> Result<()> {
        if run_git(repo, &["rev-parse", "--verify", &full_name(self.kind, &self.name)], None)?.trim() != self.id {
            bail!("{} points at another commit now; it was not deleted", self.name);
        }
        let Some((remote, branch)) = &self.on else {
            let (command, flag) = if self.kind == RefKind::Tag { ("tag", "-d") } else { ("branch", "-D") };
            return run_git(repo, &[command, flag, "--", &self.name], None).map(drop);
        };
        let there = full_name(RefKind::Local, branch);
        // Only the commit that was asked about: not one pushed there since.
        let lease = format!("--force-with-lease={there}:{}", self.id);
        remote::run_streaming(repo, &["push", &lease, "--delete", remote, &there], &channel().0, cancel).map(drop).map_err(|error| {
            let said = error.to_string();
            if said.contains("(stale info)") {
                anyhow!("{branch} has changed on {remote}, or is gone there; nothing was deleted. Fetch to see what is there now.")
            } else if said == "cancelled" {
                anyhow!("Cancelled. Fetch to see whether {branch} is still on {remote}.")
            } else {
                error
            }
        })
    }
}

/// Make the branch `name` where `from` is, or at HEAD, and perhaps check it
/// out. If not, says which commit it is at, and its time.
pub fn create(repo: &Path, name: &str, from: Option<&BranchRef>, checkout: bool) -> Result<Option<(ObjectId, i64)>> {
    let from = from.map(|from| full_name(from.kind, &from.full));
    // One made from origin/main is not for pushing to main.
    let mut args = if checkout { vec!["switch", "--no-track", "-c", name] } else { vec!["branch", "--no-track", "--", name] };
    args.extend(from.as_deref());
    run_git(repo, &args, None)?;
    if checkout {
        return Ok(None);
    }
    let at = run_git(repo, &["log", "-1", "--no-show-signature", "--format=%H %ct", &full_name(RefKind::Local, name), "--"], None)?;
    let (id, time) = at.trim().split_once(' ').context("git did not say where the branch is")?;
    Ok(Some((ObjectId::from_hex(id.as_bytes())?, time.parse()?)))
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
    check_free(catalog, to, Some(from))
}

/// Why there can be no new branch with this name, if so. Git checks again.
pub fn check_new(catalog: &Catalog, name: &str) -> Result<(), String> {
    check_name(name)?;
    check_free(catalog, name, None)
}

/// `from` is the branch that gets the name, whose own does not matter.
fn check_free(catalog: &Catalog, to: &str, from: Option<&str>) -> Result<(), String> {
    // A branch "a" and a branch "a/b" cannot both be there.
    let within = |outer: &str, inner: &str| inner.strip_prefix(outer).is_some_and(|rest| rest.starts_with('/'));
    for other in catalog.local_names() {
        if other == to {
            return Err(format!("There is a branch {to} already"));
        }
        if Some(other) != from && (within(other, to) || within(to, other)) {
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
        let go = Arc::new(AtomicBool::new(false));
        topic.run(&repo, &go).unwrap();
        assert!(topic.loses_commits() && topic.done().starts_with("Deleted topic; it was at "));
        mid.run(&repo, &go).unwrap();
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "more"]);
        git(&repo, &["branch", "-q", "-f", "far", "main"]);
        assert!(far.run(&repo, &go).unwrap_err().to_string().contains("another commit"));
        assert_eq!(names(&repo), "far main v1");
        assert!(!can_delete(&find(&repo, "main")) && can_delete(&find(&repo, "origin/far")) && can_delete(&find(&repo, "far")));
    }

    /// `branched`, with its origin a real one that has main and team/far, the
    /// second with a commit of its own.
    fn with_origin() -> (TempDir, PathBuf, PathBuf) {
        let (tmp, repo) = branched();
        let bare = repo.join(".git/origin.git");
        git(&repo, &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]);
        git(&repo, &["update-ref", "-d", "refs/remotes/origin/far"]);
        git(&repo, &["remote", "set-url", "origin", bare.to_str().unwrap()]);
        git(&repo, &["switch", "-q", "far"]);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "far one"]);
        git(&repo, &["push", "-q", "origin", "main", "far:team/far"]);
        git(&repo, &["branch", "-q", "--set-upstream-to=origin/team/far"]);
        git(&repo, &["switch", "-q", "main"]);
        (tmp, repo, bare)
    }

    fn there(bare: &Path) -> String {
        git(bare, &["for-each-ref", "--format=%(refname:short)", "refs/heads"]).trim().replace('\n', " ")
    }

    #[test]
    fn deletes_a_branch_on_its_remote() {
        let (_tmp, repo, bare) = with_origin();
        let go = Arc::new(AtomicBool::new(false));
        let read = |name: &str| Deletion::read(&repo, &find(&repo, name)).unwrap();
        let far = read("origin/team/far");
        assert_eq!((far.title().as_str(), far.yes().as_str(), far.section().as_str()), ("Delete branch on origin", "Delete on origin", "remote:origin"));
        assert_eq!(
            far.question(),
            "Delete the branch team/far on origin? It is deleted there for everyone, not only here. All its commits are on other branches or tags. Your branch far, which follows it, stays. If team/far has changed on origin since the last fetch, nothing is deleted."
        );
        // Without the local one its commit is only there, also when the remote's HEAD names it.
        git(&repo, &["branch", "-q", "-D", "far"]);
        git(&repo, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/team/far"]);
        let far = read("origin/team/far");
        assert!(far.loses_commits() && far.question().contains("1 commit is on no other") && !far.question().contains("Your branch"), "{}", far.question());
        git(&repo, &["symbolic-ref", "-d", "refs/remotes/origin/HEAD"]);

        far.run(&repo, &go).unwrap();
        assert!(far.done().starts_with("Deleted team/far on origin; it was at "));
        assert_eq!(there(&bare), "main");
        assert!(!catalog(&repo).sections.iter().any(|section| section.refs.iter().any(|r| r.full == "origin/team/far")));
    }

    #[test]
    fn counts_and_fast_forwards_without_checkout() {
        assert_eq!(parse_track("ahead 2, behind 3"), (2, 3));
        assert_eq!(parse_track("behind 6"), (0, 6));
        assert_eq!(parse_track("gone"), (0, 0));
        let (_tmp, repo, _bare) = with_origin();
        // far follows origin/team/far; two more commits there.
        git(&repo, &["update-ref", "refs/remotes/origin/team/far", "topic"]);
        git(&repo, &["branch", "-q", "-f", "far", "topic~2"]);
        let counts = tracking(&repo).unwrap();
        assert_eq!(counts.get("far"), Some(&(0, 2)));
        assert_eq!(counts.len(), 1, "main is even with origin/main: {counts:?}");
        let mut catalog = catalog(&repo);
        catalog.set_tracking(&counts);
        let far = catalog.sections[0].refs.iter().find(|r| r.full == "far").unwrap().clone();
        assert_eq!((far.ahead, far.behind), (0, 2));
        assert!(can_fast_forward(&far) && !can_fast_forward(&find(&repo, "main")));
        fast_forward(&repo, &far).unwrap();
        assert_eq!(git(&repo, &["rev-parse", "far"]), git(&repo, &["rev-parse", "topic"]));
        assert_eq!(git(&repo, &["branch", "--show-current"]).trim(), "main");
        assert!(tracking(&repo).unwrap().is_empty());
        // Not when it has commits of its own, nor the checked-out one.
        git(&repo, &["switch", "-q", "far"]);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "own"]);
        git(&repo, &["switch", "-q", "main"]);
        assert_eq!(tracking(&repo).unwrap().get("far"), Some(&(1, 0)));
        let other = git(&repo, &["commit-tree", "topic^{tree}", "-p", "topic", "-m", "other"]);
        git(&repo, &["update-ref", "refs/remotes/origin/team/far", other.trim()]);
        assert_eq!(tracking(&repo).unwrap().get("far"), Some(&(1, 1)));
        assert!(fast_forward(&repo, &far).is_err());
        git(&repo, &["switch", "-q", "far"]);
        git(&repo, &["reset", "-q", "--hard", "topic~1"]);
        assert!(fast_forward(&repo, &far).is_err(), "checked out");
    }

    #[test]
    fn reads_what_annotated_tags_say() {
        let (_tmp, repo) = temp_repo();
        std::fs::write(repo.join("a.txt"), "a\n").unwrap();
        git(&repo, &["add", "a.txt"]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        git(&repo, &["tag", "light"]);
        git(&repo, &["tag", "-a", "release/v1", "-m", "Version one\n\nWith notes."]);
        let notes = tag_notes(&repo).unwrap();
        assert_eq!(notes.keys().collect::<Vec<_>>(), ["release/v1"]);
        let note = &notes["release/v1"];
        assert_eq!(note.message, "Version one\n\nWith notes.");
        assert!(!note.tagger.is_empty());
        assert_eq!(note.when.len(), "2026-01-01 10:00".len());
    }

    #[test]
    fn pushes_branches_and_tags() {
        let (_tmp, repo, bare) = with_origin();
        let go = Arc::new(AtomicBool::new(false));
        let read = |name: &str| Pushing::read(&repo, &find(&repo, name)).unwrap();
        assert!(can_push(&find(&repo, "main")) && can_push(&find(&repo, "v1")) && !can_push(&find(&repo, "origin/team/far")));

        // Not checked out, following nothing: made there, and followed.
        let topic = read("topic");
        assert_eq!((topic.title().as_str(), topic.yes().as_str()), ("Push branch", "Push to origin"));
        assert_eq!(topic.question(), "Push the branch topic to origin? It makes topic there, and topic follows it from then on.");
        topic.run(&repo, &go).unwrap();
        assert_eq!(topic.done(), "Pushed topic to origin");
        assert_eq!(there(&bare), "main team/far topic");
        assert_eq!(git(&repo, &["rev-parse", "--abbrev-ref", "topic@{upstream}"]).trim(), "origin/topic");

        // To the branch it follows, under another name.
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "on main"]);
        git(&repo, &["branch", "-q", "-f", "far", "main"]);
        let far = read("far");
        assert_eq!(far.question(), "Push the branch far to team/far on origin, which it follows? Git refuses if team/far has commits that far does not have.");
        assert!(far.run(&repo, &go).is_err(), "team/far has a commit far does not");
        git(&repo, &["branch", "-q", "-f", "far", "origin/team/far"]);
        git(&repo, &["switch", "-q", "far"]);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "far two"]);
        git(&repo, &["switch", "-q", "main"]);
        far.run(&repo, &go).unwrap();
        assert_eq!(far.done(), "Pushed far as team/far to origin");
        assert_eq!(git(&bare, &["rev-parse", "team/far"]), git(&repo, &["rev-parse", "far"]));

        let v1 = read("v1");
        assert_eq!(v1.question(), "Push the tag v1 to origin? Git refuses if origin has a tag v1 at another commit.");
        v1.run(&repo, &go).unwrap();
        assert_eq!(git(&bare, &["tag"]).trim(), "v1");

        git(&repo, &["remote", "remove", "origin"]);
        assert!(Pushing::read(&repo, &find(&repo, "main")).unwrap_err().to_string().contains("no remote"));
    }

    #[test]
    fn keeps_a_branch_that_changed_on_its_remote() {
        let (_tmp, repo, bare) = with_origin();
        let go = Arc::new(AtomicBool::new(false));
        let far = Deletion::read(&repo, &find(&repo, "origin/team/far")).unwrap();
        // Stopped at once, or just after: git may have been done by then.
        let main = Deletion::read(&repo, &find(&repo, "origin/main")).unwrap();
        assert!(main.run(&repo, &Arc::new(AtomicBool::new(true))).unwrap_err().to_string().starts_with("Cancelled. Fetch to see whether main"));
        git(&bare, &["update-ref", "refs/heads/team/far", "refs/heads/main"]);
        let error = far.run(&repo, &go).unwrap_err().to_string();
        assert!(error.contains("team/far has changed on origin") && error.contains("nothing was deleted"), "{error}");
        assert_eq!(there(&bare), "main team/far");
        // Nor after a fetch, without asking again.
        git(&repo, &["fetch", "-q"]);
        assert!(far.run(&repo, &go).unwrap_err().to_string().contains("another commit now"));
        assert_eq!(there(&bare), "main team/far");
        // The local branch's question knows when its upstream is gone.
        assert!(Deletion::read(&repo, &find(&repo, "far")).unwrap().question().contains("origin/team/far on the remote stays"));
        git(&repo, &["update-ref", "-d", "refs/remotes/origin/team/far"]);
        let far = BranchRef { upstream: Some("origin/team/far".into()), ..find(&repo, "far") };
        assert!(!Deletion::read(&repo, &far).unwrap().question().contains("stays"));
    }

    #[test]
    fn makes_a_branch_from_another() {
        let (_tmp, repo) = branched();
        git(&repo, &["config", "branch.autoSetupMerge", "always"]);
        let at = |name: &str| git(&repo, &["rev-parse", &format!("{name}^{{commit}}")]).trim().to_string();
        let current = || git(&repo, &["branch", "--show-current"]).trim().to_string();
        let (id, time) = create(&repo, "new/one", Some(&find(&repo, "topic")), false).unwrap().unwrap();
        assert_eq!((id.to_string(), at("new/one"), current()), (at("topic"), at("topic"), "main".into()));
        assert!(time > 1_000_000_000);
        // Of a remote: it does not follow that one.
        create(&repo, "from-far", Some(&find(&repo, "origin/far")), true).unwrap();
        assert_eq!((current(), find(&repo, "from-far").upstream), ("from-far".into(), None));
        // An annotated tag, with the name of a branch.
        git(&repo, &["tag", "-a", "-m", "a tag", "topic", "v1"]);
        let tag = BranchRef { kind: RefKind::Tag, ..find(&repo, "topic") };
        create(&repo, "from-tag", Some(&tag), false).unwrap();
        assert_eq!(at("from-tag"), at("v1"));
        git(&repo, &["switch", "-q", "topic"]);
        create(&repo, "here", None, true).unwrap();
        assert_eq!((at("here"), current()), (at("refs/heads/topic"), "here".into()));
        assert!(create(&repo, "main", None, false).is_err() && create(&repo, "-d", None, false).is_err());

        let catalog = catalog(&repo);
        let problem = |name: &str| check_new(&catalog, name).err().unwrap_or_default();
        assert_eq!((problem("fresh"), problem("")), (String::new(), "Enter a name".into()));
        assert_eq!(problem("main"), "There is a branch main already");
        assert!(problem("new").starts_with("Not beside the branch new/one"));
    }

    #[test]
    fn the_first_branch_of_an_empty_repository_can_have_another_name() {
        let (_tmp, repo) = temp_repo();
        assert!(create(&repo, "first", None, false).is_err());
        assert_eq!(create(&repo, "first", None, true).unwrap(), None);
        assert_eq!(git(&repo, &["branch", "--show-current"]).trim(), "first");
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
