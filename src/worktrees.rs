//! Linked worktrees: the other folders checked out from the same
//! repository, each on its own branch. Listed, added and removed with
//! `git worktree`; its list says which are locked or have lost their folder,
//! which gix does not. No UI code here.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

use crate::cloning;
use crate::commit_ops::check_name;
use crate::repos;
use crate::worktree::{probe_git, run_git};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    /// The branch checked out, without `refs/heads/`; `None` when detached.
    pub branch: Option<String>,
    /// The first worktree: the repository's own folder. It cannot be removed.
    pub main: bool,
    pub bare: bool,
    /// Kept from being removed or pruned (`git worktree lock`), and why.
    pub locked: Option<String>,
    /// Its folder is gone: only git's note of it is left, to prune.
    pub prunable: bool,
}

impl Worktree {
    /// What its row says beside the path: its branch, or why it is unusual.
    pub fn state(&self) -> String {
        if self.prunable {
            return "folder gone".into();
        }
        let branch = match (&self.branch, self.bare) {
            (_, true) => "bare".to_string(),
            (Some(branch), _) => branch.clone(),
            (None, _) => "detached".into(),
        };
        if self.locked.is_some() { format!("{branch}, locked") } else { branch }
    }

    /// Why it cannot be removed, if it cannot.
    pub fn cannot_remove(&self) -> Option<&'static str> {
        if self.main {
            Some("The repository's own folder cannot be removed")
        } else if self.locked.is_some() {
            Some("It is locked (git worktree unlock)")
        } else {
            None
        }
    }
}

/// The worktrees in `git worktree list --porcelain`, the main one first.
pub fn parse(text: &str) -> Vec<Worktree> {
    let mut all: Vec<Worktree> = Vec::new();
    for line in text.lines() {
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        if key == "worktree" {
            let main = all.is_empty();
            all.push(Worktree { path: repos::normalize(Path::new(value)), branch: None, main, bare: false, locked: None, prunable: false });
            continue;
        }
        let Some(last) = all.last_mut() else { continue };
        match key {
            "branch" => last.branch = Some(value.strip_prefix("refs/heads/").unwrap_or(value).to_string()),
            "bare" => last.bare = true,
            "locked" => last.locked = Some(value.to_string()),
            "prunable" => last.prunable = true,
            _ => {}
        }
    }
    all
}

/// The worktrees of the repository at `repo`. Git says their paths with links
/// resolved; the one at `repo` keeps the path it was asked with, so that it
/// is known as the open one.
pub fn list(repo: &Path) -> Result<Vec<Worktree>> {
    let mut all = parse(&run_git(repo, &["worktree", "list", "--porcelain"], None)?);
    if let Ok(real) = repo.canonicalize()
        && let Some(here) = all.iter_mut().find(|worktree| worktree.path.canonicalize().is_ok_and(|path| path == real))
    {
        here.path = repos::normalize(repo);
    }
    Ok(all)
}

/// Where a worktree for `branch` goes when nothing else is said: beside the
/// repository's folder, named after both, as `dogit-topic-x` for `topic/x`.
pub fn suggested_folder(repo: &Path, branch: &str) -> PathBuf {
    let name = repos::display_name(repo);
    let branch: String = branch.trim().chars().map(|c| if c == '/' || c == '\\' { '-' } else { c }).collect();
    let folder = if branch.is_empty() { format!("{name}-") } else { format!("{name}-{branch}") };
    cloning::default_parent(Some(repo)).join(folder)
}

/// What is wrong with the branch's name or the folder, if anything.
pub fn check_add(branch: &str, folder: &str) -> Result<PathBuf, String> {
    check_name(branch.trim()).map_err(|problem| format!("Branch: {problem}."))?;
    let path = cloning::check_init(folder)?;
    if path.read_dir().is_ok_and(|mut entries| entries.next().is_some()) {
        return Err("The folder has to be new or empty.".into());
    }
    Ok(path)
}

/// Check out `branch` in a new worktree at `folder`: the branch that is
/// there, or a new one made at the current commit. Its folder.
pub fn add(repo: &Path, branch: &str, folder: &Path) -> Result<PathBuf> {
    let branch = branch.trim();
    let target = folder.to_string_lossy();
    let exists = probe_git(repo, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")]).is_ok();
    if exists {
        run_git(repo, &["worktree", "add", "--", &target, branch], None)?;
    } else {
        run_git(repo, &["worktree", "add", "-b", branch, "--", &target], None)?;
    }
    Ok(repos::normalize(folder))
}

/// Take a worktree away: its folder (git refuses while it has changes that
/// are not committed) and git's note of it. Its branch stays.
pub fn remove(repo: &Path, worktree: &Worktree) -> Result<()> {
    if let Some(why) = worktree.cannot_remove() {
        bail!("{why}");
    }
    if worktree.prunable {
        run_git(repo, &["worktree", "prune"], None)?;
    } else {
        run_git(repo, &["worktree", "remove", "--", &worktree.path.to_string_lossy()], None)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::tests_support::{git, temp_dir, temp_repo};

    #[test]
    fn reads_gits_list() {
        let text = "worktree /code/app\nHEAD 1111\nbranch refs/heads/main\n\nworktree /code/app-topic\nHEAD 2222\nbranch refs/heads/topic/x\nlocked on a stick\n\nworktree /code/gone\nHEAD 3333\ndetached\nprunable gitdir file points to non-existent location\n";
        let all = parse(text);
        assert_eq!(all.len(), 3);
        assert!(all[0].main && !all[1].main);
        assert_eq!(all.iter().map(Worktree::state).collect::<Vec<_>>(), ["main", "topic/x, locked", "folder gone"]);
        assert_eq!((all[0].cannot_remove().is_some(), all[1].cannot_remove().is_some(), all[2].cannot_remove()), (true, true, None));
    }

    #[test]
    fn suggests_a_folder_beside_the_repository() {
        let repo = Path::new(if cfg!(windows) { "C:\\code\\app" } else { "/code/app" });
        assert_eq!(suggested_folder(repo, "topic/x").file_name().unwrap(), "app-topic-x");
        assert!(check_add("bad name", "/x").unwrap_err().starts_with("Branch:"));
    }

    #[test]
    fn adds_opens_and_removes_worktrees() {
        let (_tmp, repo) = temp_repo();
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "first"]);
        git(&repo, &["branch", "old"]);
        let out = temp_dir();
        let (new, existing) = (out.0.join("new"), out.0.join("existing"));
        assert!(check_add("fresh", &new.to_string_lossy()).is_ok());
        assert_eq!(add(&repo, "fresh", &new).unwrap(), repos::normalize(&new));
        add(&repo, "old", &existing).unwrap();
        let all = list(&repo).unwrap();
        // The main one first, then by folder.
        assert_eq!(all.iter().map(|w| w.branch.clone().unwrap()).collect::<Vec<_>>(), ["main", "old", "fresh"]);
        let fresh = all[2].clone();
        // Git resolves links and short names, which the temporary folder has on
        // macOS and Windows.
        assert_eq!(fresh.path.canonicalize().unwrap(), new.canonicalize().unwrap());
        // The one asked from is spelled as it was asked, to be known as the open one.
        assert!(repos::same_path(&list(&new).unwrap()[2].path, &new));
        assert!(repos::same_path(&list(&repo).unwrap()[0].path, &repo));
        // A branch checked out in another worktree cannot be added again.
        assert!(add(&repo, "old", &out.0.join("again")).is_err());
        // Not with changes in it; the branch stays.
        std::fs::write(new.join("x.txt"), "x").unwrap();
        assert!(remove(&repo, &fresh).is_err());
        std::fs::remove_file(new.join("x.txt")).unwrap();
        remove(&repo, &fresh).unwrap();
        assert!(!new.exists());
        assert!(git(&repo, &["branch", "--list", "fresh"]).contains("fresh"));
        // A folder deleted by hand is pruned.
        std::fs::remove_dir_all(&existing).unwrap();
        let gone = list(&repo).unwrap().pop().unwrap();
        assert!(gone.prunable);
        remove(&repo, &gone).unwrap();
        assert_eq!(list(&repo).unwrap().len(), 1);
        assert!(remove(&repo, &list(&repo).unwrap()[0]).is_err());
    }
}
