//! Cloning a repository and making a new one: the folder a URL suggests,
//! what is checked before, and the git commands (`git clone --progress`,
//! `git init`). UI-free.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::Sender;

use anyhow::{Context, Result, bail};

use crate::remote;
use crate::repos;
use crate::worktree::run_git;

/// The folder name a repository's URL or path suggests: "dogit" for
/// "https://github.com/someone/dogit.git", "git@host:a/dogit" or "C:\src\dogit".
pub fn name_from_url(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches(['/', '\\']);
    let last = url.rsplit(['/', '\\', ':']).next()?;
    let name = last.strip_suffix(".git").unwrap_or(last);
    (!name.is_empty() && name != "." && name != "..").then(|| name.to_string())
}

/// Where a new repository goes by default: beside the one open, or in the
/// home folder.
pub fn default_parent(current: Option<&Path>) -> PathBuf {
    if let Some(parent) = current.and_then(Path::parent).filter(|parent| parent.is_dir()) {
        return parent.to_path_buf();
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
    home.map(PathBuf::from).unwrap_or_default()
}

/// Why a folder cannot take a clone or a new repository, if it cannot.
fn check_folder(folder: &str) -> Result<PathBuf, String> {
    let folder = folder.trim();
    if folder.is_empty() {
        return Err("Choose the folder for it.".into());
    }
    let path = PathBuf::from(folder);
    if !path.is_absolute() {
        return Err("The folder has to be a full path.".into());
    }
    if path.is_file() {
        return Err(format!("{} is a file.", path.display()));
    }
    Ok(path)
}

fn is_empty_dir(path: &Path) -> bool {
    path.read_dir().is_ok_and(|mut entries| entries.next().is_none())
}

/// The folder to clone `url` into, or what is wrong with them.
pub fn check_clone(url: &str, folder: &str) -> Result<PathBuf, String> {
    if url.trim().is_empty() {
        return Err("Type or paste the URL of the repository.".into());
    }
    let path = check_folder(folder)?;
    if path.exists() && !is_empty_dir(&path) {
        return Err(format!("{} is not empty.", path.display()));
    }
    Ok(path)
}

/// The folder for a new repository, or what is wrong with it. A folder that
/// is a repository already is opened instead.
pub fn check_init(folder: &str) -> Result<PathBuf, String> {
    check_folder(folder)
}

/// Clone `url` into `folder`, which `check_clone` passed, sending git's
/// progress lines. A folder made for it is taken away again when the clone
/// fails or is cancelled. Returns the new repository's folder.
pub fn clone(url: &str, folder: &Path, progress: &Sender<String>, cancel: &Arc<AtomicBool>) -> Result<PathBuf> {
    let existed = folder.exists();
    // git needs a folder that is there to start in; the clone's path is a full one.
    let start = folder.ancestors().skip(1).find(|dir| dir.is_dir()).context("no folder above it exists")?;
    let target = folder.to_string_lossy();
    let result = remote::run_streaming(start, &["clone", "--progress", "--", url.trim(), &target], progress, cancel);
    if let Err(error) = result {
        if !existed && folder.exists() {
            let _ = std::fs::remove_dir_all(folder);
        }
        return Err(error);
    }
    Ok(repos::normalize(folder))
}

/// Make a new repository in `folder` (made if it is not there), or find the
/// one that is there. Returns its top folder.
pub fn init(folder: &Path) -> Result<PathBuf> {
    if let Ok(repo) = gix::discover(folder)
        && repo.workdir().is_some_and(|top| repos::same_path(top, folder))
    {
        return Ok(repos::normalize(folder));
    }
    std::fs::create_dir_all(folder).with_context(|| format!("could not make {}", folder.display()))?;
    run_git(folder, &["init", "--quiet"], None)?;
    if !folder.join(".git").exists() {
        bail!("git init made no repository in {}", folder.display());
    }
    Ok(repos::normalize(folder))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::tests_support::{git, temp_dir, temp_repo};

    #[test]
    fn names_a_folder_after_the_url() {
        assert_eq!(name_from_url("https://github.com/someone/dogit.git").as_deref(), Some("dogit"));
        assert_eq!(name_from_url("https://github.com/someone/dogit/").as_deref(), Some("dogit"));
        assert_eq!(name_from_url("git@github.com:someone/dogit.git").as_deref(), Some("dogit"));
        assert_eq!(name_from_url("host:dogit").as_deref(), Some("dogit"));
        assert_eq!(name_from_url(r"C:\src\dogit").as_deref(), Some("dogit"));
        assert_eq!(name_from_url("  ").as_deref(), None);
        assert_eq!(name_from_url("https://host/.git").as_deref(), None);
    }

    #[test]
    fn checks_the_folder_first() {
        let tmp = temp_dir();
        let dir = &tmp.0;
        let at = |name: &str| dir.join(name).to_string_lossy().into_owned();
        assert_eq!(check_clone("", &at("x")), Err("Type or paste the URL of the repository.".into()));
        assert_eq!(check_clone("u", " "), Err("Choose the folder for it.".into()));
        assert_eq!(check_clone("u", "relative"), Err("The folder has to be a full path.".into()));
        assert_eq!(check_clone("u", &at("new")), Ok(dir.join("new")));
        std::fs::create_dir(dir.join("empty")).unwrap();
        assert_eq!(check_clone("u", &at("empty")), Ok(dir.join("empty")));
        std::fs::write(dir.join("empty/f"), "f").unwrap();
        assert_eq!(check_clone("u", &at("empty")), Err(format!("{} is not empty.", dir.join("empty").display())));
        assert_eq!(check_init(&at("empty/f")), Err(format!("{} is a file.", dir.join("empty/f").display())));
        assert_eq!(check_init(&at("empty")), Ok(dir.join("empty")));
    }

    #[test]
    fn clones_with_progress_and_cleans_up_after_a_failure() {
        let (_tmp, source) = temp_repo();
        std::fs::write(source.join("a.txt"), "a").unwrap();
        git(&source, &["add", "."]);
        git(&source, &["commit", "-q", "-m", "first"]);
        let tmp = temp_dir();
        let folder = tmp.0.join("deep").join("copy");
        let (sender, progress) = std::sync::mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let cloned = clone(&source.to_string_lossy(), &folder, &sender, &cancel).unwrap();
        assert_eq!(cloned, repos::normalize(&folder));
        assert_eq!(git(&folder, &["log", "--format=%s"]).trim(), "first");
        assert!(progress.try_iter().any(|line| line.starts_with("Cloning into")));
        // Nothing is left of a clone that fails.
        let missing = tmp.0.join("missing");
        let failed = tmp.0.join("failed");
        assert!(clone(&missing.to_string_lossy(), &failed, &sender, &cancel).is_err());
        assert!(!failed.exists());
    }

    #[test]
    fn makes_a_new_repository_or_finds_the_one_there() {
        let tmp = temp_dir();
        let folder = tmp.0.join("a").join("new");
        assert_eq!(init(&folder).unwrap(), repos::normalize(&folder));
        assert!(folder.join(".git").is_dir());
        std::fs::write(folder.join(".git/marker"), "kept").unwrap();
        // Not made again.
        assert_eq!(init(&folder).unwrap(), repos::normalize(&folder));
        assert!(folder.join(".git/marker").exists());
        // A folder inside it gets its own.
        let inner = folder.join("inner");
        init(&inner).unwrap();
        assert!(inner.join(".git").is_dir());
    }
}
