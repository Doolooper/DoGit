//! Opening a file's changes in the diff tool of the user's git config, with
//! `git difftool`: what it is called, and what git is asked for a file in
//! the working copy, in the index or between two commits. No UI code here.

use std::path::Path;

use anyhow::Result;
use gix::ObjectId;

use crate::worktree::run_git;

/// The tree with nothing in it: the "before" of a commit without a parent.
pub const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// The diff tool from the user's git config, as `git difftool` picks it:
/// `diff.guitool`, `diff.tool`, then the merge tool. DoGit offers it only
/// when one is set: without one git would start a terminal tool that has no
/// terminal here.
pub fn tool(repo: &gix::Repository) -> Option<String> {
    let config = repo.config_snapshot();
    let config = config.plumbing();
    // Tests read only the repository's own config, not that of the machine they run on.
    let read = |key: &str| if cfg!(test) { config.string_filter(key, |meta| meta.source == gix::config::Source::Local) } else { config.string(key) };
    ["diff.guitool", "diff.tool", "merge.guitool", "merge.tool"].iter().find_map(|key| read(key).map(|value| value.to_string()).filter(|value| !value.is_empty()))
}

/// What `git difftool` is asked for one file. `old_path` is its path before a
/// rename, when it was renamed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// The file against what is staged.
    Unstaged { path: String },
    /// What is staged against the last commit.
    Staged { path: String, old_path: Option<String> },
    /// Between two commits; `from` is `None` for nothing (a first commit).
    Commits { from: Option<ObjectId>, to: ObjectId, path: String, old_path: Option<String> },
}

impl Ask {
    /// The arguments to git, for `tool`. It is named: `git difftool` alone
    /// reads only `diff.tool` and `merge.tool`, not the GUI ones, and falls
    /// back to a terminal tool.
    pub fn args(&self, tool: &str) -> Vec<String> {
        let mut args: Vec<String> = vec!["difftool".into(), "--no-prompt".into(), format!("--tool={tool}")];
        let paths = |path: &String, old_path: &Option<String>| -> Vec<String> { old_path.iter().cloned().chain([path.clone()]).collect() };
        let files = match self {
            Ask::Unstaged { path } => vec![path.clone()],
            Ask::Staged { path, old_path } => {
                args.extend(["--cached", "-M"].map(String::from));
                paths(path, old_path)
            }
            Ask::Commits { from, to, path, old_path } => {
                args.push("-M".into());
                args.push(from.map_or_else(|| EMPTY_TREE.to_string(), |id| id.to_string()));
                args.push(to.to_string());
                paths(path, old_path)
            }
        };
        args.push("--".into());
        args.extend(files);
        args
    }
}

/// Open the tool and wait until it is closed: git takes its files for the
/// commits' side away after that.
pub fn run(repo: &Path, tool: &str, ask: &Ask) -> Result<()> {
    let args = ask.args(tool);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    run_git(repo, &args, None).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::tests_support::{git, temp_repo};

    #[test]
    fn asks_git_for_each_side() {
        let id = ObjectId::from_hex(b"1111111111111111111111111111111111111111").unwrap();
        assert_eq!(Ask::Unstaged { path: "a.txt".into() }.args("meld").join(" "), "difftool --no-prompt --tool=meld -- a.txt");
        assert_eq!(Ask::Staged { path: "b".into(), old_path: Some("a".into()) }.args("meld").join(" "), "difftool --no-prompt --tool=meld --cached -M -- a b");
        let first = Ask::Commits { from: None, to: id, path: "a".into(), old_path: None };
        assert_eq!(first.args("meld").join(" "), format!("difftool --no-prompt --tool=meld -M {EMPTY_TREE} {id} -- a"));
    }

    #[test]
    fn finds_the_tool_and_runs_it() {
        let (_tmp, repo) = temp_repo();
        let tool = || tool(&gix::open(&repo).unwrap());
        assert_eq!(tool(), None);
        git(&repo, &["config", "merge.tool", "kdiff3"]);
        assert_eq!(tool().as_deref(), Some("kdiff3"));
        // A GUI tool comes first, and is the one git runs, though `diff.tool` names another.
        git(&repo, &["config", "diff.tool", "vimdiff"]);
        git(&repo, &["config", "diff.guitool", "probe"]);
        assert_eq!(tool().as_deref(), Some("probe"));

        // A tool that only writes down what it was given.
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        git(&repo, &["add", "a.txt"]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        std::fs::write(repo.join("a.txt"), "two\n").unwrap();
        let seen = repo.join(".git").join("seen.txt");
        let seen_arg = seen.to_string_lossy().replace('\\', "/");
        git(&repo, &["config", "difftool.probe.cmd", &format!("cat \"$LOCAL\" \"$REMOTE\" > '{seen_arg}'")]);
        run(&repo, "probe", &Ask::Unstaged { path: "a.txt".into() }).unwrap();
        assert_eq!(std::fs::read_to_string(&seen).unwrap(), "one\ntwo\n");
        let head = ObjectId::from_hex(git(&repo, &["rev-parse", "HEAD"]).trim().as_bytes()).unwrap();
        run(&repo, "probe", &Ask::Commits { from: None, to: head, path: "a.txt".into(), old_path: None }).unwrap();
        assert_eq!(std::fs::read_to_string(&seen).unwrap(), "one\n");
    }
}
