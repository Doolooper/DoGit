//! The repository's remotes: reading them with gix, and adding, renaming,
//! removing them and changing their URL with `git remote`. UI-free.

use std::path::Path;

use anyhow::Result;
use gix::remote::Direction;

use crate::worktree::run_git;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    pub name: String,
    /// Where it fetches from; `None` when git has no URL for it.
    pub url: Option<String>,
    /// Where it pushes to, when that is another URL.
    pub push_url: Option<String>,
}

/// The remotes, by name.
pub fn list(repo: &gix::Repository) -> Result<Vec<Remote>> {
    let mut remotes = Vec::new();
    for name in repo.remote_names() {
        let name = name.to_string();
        let remote = repo.find_remote(name.as_str())?;
        let url = remote.url(Direction::Fetch).map(|url| url.to_bstring().to_string());
        let push = remote.url(Direction::Push).map(|url| url.to_bstring().to_string());
        let push_url = push.filter(|push| Some(push) != url.as_ref());
        remotes.push(Remote { name, url, push_url });
    }
    remotes.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(remotes)
}

/// Why `name` will not do for a remote, beside `taken`; `None` when it will.
pub fn name_problem(name: &str, taken: &[Remote]) -> Option<&'static str> {
    if name.is_empty() {
        return Some("Enter a name");
    }
    let bad_char = |c: char| c.is_whitespace() || c.is_control() || "~^:?*[\\".contains(c);
    if name.chars().any(bad_char) || name.contains("..") || name.contains("@{") || name.contains("//") {
        return Some("A name has no spaces, and none of ~ ^ : ? * [ \\ or ..");
    }
    if name.starts_with(['-', '.', '/']) || name.ends_with(['/', '.']) || name.ends_with(".lock") {
        return Some("A name does not start with - . or /, nor end with / . or .lock");
    }
    if taken.iter().any(|remote| remote.name == name) {
        return Some("There is a remote with this name");
    }
    None
}

/// Why `url` will not do; `None` when it will. git says the rest when it is used.
pub fn url_problem(url: &str) -> Option<&'static str> {
    if url.is_empty() {
        Some("Enter the URL or path of the repository")
    } else if url.starts_with('-') || url.chars().any(char::is_whitespace) {
        Some("A URL does not start with - or have spaces")
    } else {
        None
    }
}

pub fn add(repo: &Path, name: &str, url: &str) -> Result<()> {
    run_git(repo, &["remote", "add", name, url], None).map(drop)
}

/// Rename it: its remote branches and the branches following them go with it.
pub fn rename(repo: &Path, old: &str, new: &str) -> Result<()> {
    run_git(repo, &["remote", "rename", old, new], None).map(drop)
}

/// Remove it, its remote branches, and what follows them.
pub fn remove(repo: &Path, name: &str) -> Result<()> {
    run_git(repo, &["remote", "remove", name], None).map(drop)
}

/// Fetch from `url` from now on (and push there, without a push URL of its own).
pub fn set_url(repo: &Path, name: &str, url: &str) -> Result<()> {
    run_git(repo, &["remote", "set-url", name, url], None).map(drop)
}

/// What is asked before removing `remote`.
pub fn remove_question(remote: &Remote) -> String {
    format!(
        "Remove the remote {}? Its remote branches go from this repository, and branches following them follow nothing; nothing changes on the server.",
        remote.name
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::tests_support::{git, temp_repo};

    fn remotes(repo: &Path) -> Vec<Remote> {
        list(&gix::open(repo).unwrap()).unwrap()
    }

    fn remote(name: &str, url: &str) -> Remote {
        Remote { name: name.into(), url: Some(url.into()), push_url: None }
    }

    #[test]
    fn checks_names_and_urls() {
        let taken = [remote("origin", "x")];
        assert_eq!(name_problem("upstream", &taken), None);
        assert_eq!(name_problem("me/fork", &taken), None);
        assert_eq!(name_problem("origin", &taken), Some("There is a remote with this name"));
        for bad in ["my fork", "a..b", "a:b", "-x", ".x", "x/", "x.lock", "a//b"] {
            assert!(name_problem(bad, &taken).is_some(), "{bad}");
        }
        assert_eq!(url_problem("https://example.com/a.git"), None);
        assert_eq!(url_problem("../other"), None);
        assert!(url_problem("").is_some() && url_problem("--upload-pack=x").is_some() && url_problem("a b").is_some());
    }

    #[test]
    fn adds_renames_changes_and_removes() {
        let (_tmp, repo) = temp_repo();
        let (_other_tmp, other) = temp_repo();
        let other_url = other.to_string_lossy().replace('\\', "/");
        for dir in [&repo, &other] {
            git(dir, &["commit", "-q", "--allow-empty", "-m", "one"]);
        }
        assert_eq!(remotes(&repo), []);
        add(&repo, "origin", &other_url).unwrap();
        add(&repo, "backup", "https://example.com/backup.git").unwrap();
        assert_eq!(remotes(&repo), [remote("backup", "https://example.com/backup.git"), remote("origin", &other_url)]);
        assert!(add(&repo, "origin", "x").is_err(), "git refuses a name that is taken");

        // A branch following a remote one follows it under the new name.
        git(&repo, &["fetch", "-q", "origin"]);
        git(&repo, &["branch", "-q", "--set-upstream-to=origin/main", "main"]);
        rename(&repo, "origin", "upstream").unwrap();
        assert_eq!(git(&repo, &["rev-parse", "--abbrev-ref", "main@{upstream}"]).trim(), "upstream/main");

        set_url(&repo, "backup", "https://example.com/moved.git").unwrap();
        git(&repo, &["remote", "set-url", "--push", "backup", "https://example.com/push.git"]);
        let backup = Remote { push_url: Some("https://example.com/push.git".into()), ..remote("backup", "https://example.com/moved.git") };
        assert_eq!(remotes(&repo)[0], backup);
        assert!(remove_question(&backup).starts_with("Remove the remote backup?"));

        remove(&repo, "upstream").unwrap();
        assert_eq!(remotes(&repo), [backup]);
        assert!(git(&repo, &["branch", "-r"]).trim().is_empty());
    }
}
