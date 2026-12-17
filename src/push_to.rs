//! Pushing the current branch to a remote and a branch there that are chosen:
//! what there is to choose from, where to start, and the git arguments.
//! `remote.rs` runs it. No UI code here.

use std::collections::HashSet;
use std::path::Path;

use anyhow::{Result, bail};

use crate::commit_ops::check_name;
use crate::worktree::run_git;

/// Where a branch can be pushed to.
#[derive(Debug)]
pub struct Places {
    pub branch: String,
    /// `origin` first. Never empty.
    pub remotes: Vec<String>,
    /// The place in `remotes` and the branch there to begin with: where it is pushed now.
    pub start: (usize, String),
    /// The remote and the branch there that it follows.
    upstream: Option<(String, String)>,
    /// The branches of the remotes as they were last fetched: "origin/main".
    known: HashSet<String>,
}

/// A push to a place that was chosen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PushTo {
    branch: String,
    remote: String,
    /// The branch there: "main".
    there: String,
    /// Make it the upstream.
    pub follow: bool,
    /// It is that already.
    pub is_upstream: bool,
}

impl Places {
    pub fn read(repo: &Path, branch: &str) -> Result<Self> {
        let out = run_git(repo, &["remote"], None)?;
        let mut remotes: Vec<String> = out.lines().map(|line| line.trim().to_string()).filter(|name| !name.is_empty()).collect();
        if remotes.is_empty() {
            bail!("this repository has no remote to push to");
        }
        remotes.sort_by(|a, b| (a != "origin", a).cmp(&(b != "origin", b)));
        // The push remote is there only when it is set, for this branch or for all.
        let format = "--format=%(upstream:remotename)%00%(upstream:remoteref)%00%(push:remotename)";
        let out = run_git(repo, &["for-each-ref", format, &format!("refs/heads/{branch}")], None)?;
        let fields: Vec<&str> = out.trim_end_matches(['\r', '\n']).split('\0').collect();
        let &[follows, there, pushes] = fields.as_slice() else { bail!("there is no commit on {branch} to push") };
        // One that follows another local branch has the remote ".".
        let upstream = there.strip_prefix("refs/heads/").filter(|_| remotes.iter().any(|name| name == follows)).map(|there| (follows.to_string(), there.to_string()));
        let at = [pushes, follows].iter().find_map(|name| remotes.iter().position(|remote| remote == name)).unwrap_or(0);
        let there = upstream.as_ref().filter(|(remote, _)| *remote == remotes[at]).map_or(branch, |(_, there)| there);
        let start = (at, there.to_string());
        let known = run_git(repo, &["for-each-ref", "--format=%(refname:lstrip=2)", "refs/remotes"], None)?.lines().map(String::from).collect();
        Ok(Self { branch: branch.into(), remotes, start, upstream, known })
    }

    /// Whether it follows this branch of the remote at `at` already.
    pub fn is_upstream(&self, at: usize, there: &str) -> bool {
        self.upstream.as_ref().is_some_and(|(remote, name)| *remote == self.remotes[at] && name == there)
    }

    pub fn has_upstream(&self) -> bool {
        self.upstream.is_some()
    }

    /// What a push to the branch `there` would find.
    pub fn about(&self, at: usize, there: &str) -> String {
        let (branch, remote) = (&self.branch, &self.remotes[at]);
        if self.is_upstream(at, there) {
            format!("This is the upstream of {branch}.")
        } else if self.known.contains(&format!("{remote}/{there}")) {
            format!("{there} is on {remote} already. Git refuses if it has commits that {branch} does not have.")
        } else {
            format!("This makes a new branch {there} on {remote}.")
        }
    }

    /// The push, or why there cannot be a branch with this name.
    pub fn push(&self, at: usize, there: &str, follow: bool) -> Result<PushTo, &'static str> {
        check_name(there)?;
        let is_upstream = self.is_upstream(at, there);
        Ok(PushTo { branch: self.branch.clone(), remote: self.remotes[at].clone(), there: there.into(), follow: follow && !is_upstream, is_upstream })
    }
}

impl PushTo {
    /// The git command line (after `git`). Never by force.
    pub fn args(&self) -> Vec<String> {
        let mut args = vec!["push".to_string(), "--progress".into()];
        if self.follow {
            args.push("--set-upstream".into());
        }
        args.extend([self.remote.clone(), format!("refs/heads/{}:refs/heads/{}", self.branch, self.there)]);
        args
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::{self, RemoteOp};
    use crate::worktree::tests_support::{TempDir, git, temp_repo};
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;
    use std::sync::mpsc::channel;

    /// A repository on main, pushed to origin, with a second remote "fork".
    fn two_remotes() -> (TempDir, PathBuf) {
        let (tmp, repo) = temp_repo();
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "first"]);
        for name in ["fork", "origin"] {
            let bare = repo.join(format!(".git/{name}.git"));
            git(&repo, &["init", "-q", "--bare", "-b", "main", bare.to_str().unwrap()]);
            git(&repo, &["remote", "add", name, bare.to_str().unwrap()]);
        }
        git(&repo, &["push", "-q", "-u", "origin", "main"]);
        (tmp, repo)
    }

    fn there(repo: &Path, remote: &str) -> String {
        git(&repo.join(format!(".git/{remote}.git")), &["for-each-ref", "--format=%(refname:short)", "refs/heads"]).trim().replace('\n', " ")
    }

    fn run(repo: &Path, push: PushTo) -> Result<String> {
        remote::run(repo, &RemoteOp::PushTo(push), &channel().0, &Arc::new(AtomicBool::new(false)))
    }

    #[test]
    fn starts_where_the_branch_is_pushed_now() {
        let (_tmp, repo) = two_remotes();
        let start = |branch: &str| {
            let places = Places::read(&repo, branch).unwrap();
            assert_eq!(places.remotes, ["origin", "fork"]);
            (places.remotes[places.start.0].clone(), places.start.1.clone(), places.has_upstream())
        };
        let place = |remote: &str, there: &str, follows: bool| (remote.to_string(), there.to_string(), follows);
        assert_eq!(start("main"), place("origin", "main", true));
        // Under another name there.
        git(&repo, &["branch", "-q", "--track", "mine", "origin/main"]);
        assert_eq!(start("mine"), place("origin", "main", true));
        // Following none, or a local one.
        git(&repo, &["branch", "-q", "--no-track", "topic"]);
        git(&repo, &["branch", "-q", "--track", "on-topic", "topic"]);
        assert_eq!(start("topic"), place("origin", "topic", false));
        assert_eq!(start("on-topic"), place("origin", "on-topic", false));
        // Pulled from one remote and pushed to another.
        git(&repo, &["config", "remote.pushDefault", "fork"]);
        assert_eq!(start("mine"), place("fork", "mine", true));

        assert!(Places::read(&repo, "none").unwrap_err().to_string().contains("no commit on none"));
        let (_tmp, alone) = temp_repo();
        assert!(Places::read(&alone, "main").unwrap_err().to_string().contains("no remote"));
    }

    #[test]
    fn pushes_to_the_chosen_place_and_follows_it_if_asked() {
        let (_tmp, repo) = two_remotes();
        let upstream = || git(&repo, &["rev-parse", "--abbrev-ref", "main@{upstream}"]).trim().to_string();
        let places = Places::read(&repo, "main").unwrap();
        let (origin, fork) = (0, 1);
        assert_eq!(places.about(origin, "main"), "This is the upstream of main.");
        assert_eq!(places.about(fork, "main"), "This makes a new branch main on fork.");
        assert_eq!(places.push(origin, "a b", false).unwrap_err(), check_name("a b").unwrap_err());

        run(&repo, places.push(fork, "team/main", false).unwrap()).unwrap();
        assert_eq!((there(&repo, "fork"), upstream()), ("team/main".into(), "origin/main".into()));
        assert!(Places::read(&repo, "main").unwrap().about(fork, "team/main").starts_with("team/main is on fork already."));
        run(&repo, places.push(fork, "other", true).unwrap()).unwrap();
        assert_eq!((there(&repo, "fork"), there(&repo, "origin"), upstream()), ("other team/main".into(), "main".into(), "fork/other".into()));

        // Not by force, and a tag of that name does not matter.
        git(&repo, &["tag", "main"]);
        git(&repo, &["commit", "-q", "--amend", "--allow-empty", "-m", "better"]);
        let error = run(&repo, places.push(fork, "other", false).unwrap()).unwrap_err().to_string();
        assert!(remote::needs_force(&error), "{error}");
        // The upstream stays what it is, whatever the box said.
        let push = places.push(origin, "main", true).unwrap();
        assert!(push.is_upstream && !push.follow);
    }
}
