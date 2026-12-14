//! The list of known repositories: pinned, recent and the last one opened.
//!
//! Stored as `repos.txt` in the user's settings folder, one tab-separated
//! line per entry: `pinned<TAB>path`, `recent<TAB>path`, `last<TAB>path`.
//! UI-free; the window in `repo_picker.rs` draws it.

use std::path::{Path, PathBuf};

/// Recent repositories kept, not counting pinned ones.
pub const MAX_RECENT: usize = 20;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RepoList {
    /// In the order they were pinned.
    pub pinned: Vec<PathBuf>,
    /// Newest first; never contains a pinned path.
    pub recent: Vec<PathBuf>,
    /// The repository opened most recently, pinned or not.
    pub last: Option<PathBuf>,
    /// Where to save; `None` keeps the list in memory only.
    file: Option<PathBuf>,
}

impl RepoList {
    /// Load from the user's settings folder. A missing or unreadable file is an empty list.
    pub fn load() -> Self {
        let file = settings_dir().map(|dir| dir.join("repos.txt"));
        let mut list = file.as_deref().and_then(|f| std::fs::read_to_string(f).ok()).map(|t| Self::parse(&t)).unwrap_or_default();
        list.file = file;
        list
    }

    #[cfg(test)]
    pub fn with_file(file: PathBuf) -> Self {
        let mut list = std::fs::read_to_string(&file).map(|t| Self::parse(&t)).unwrap_or_default();
        list.file = Some(file);
        list
    }

    pub fn parse(text: &str) -> Self {
        let mut list = Self::default();
        for line in text.lines() {
            let Some((kind, path)) = line.split_once('\t') else {
                continue;
            };
            let path = PathBuf::from(path.trim_end_matches('\r'));
            if path.as_os_str().is_empty() {
                continue;
            }
            match kind {
                "pinned" if !contains(&list.pinned, &path) => list.pinned.push(path),
                "recent" if !contains(&list.pinned, &path) && !contains(&list.recent, &path) => list.recent.push(path),
                "last" => list.last = Some(path),
                _ => {}
            }
        }
        list.recent.truncate(MAX_RECENT);
        list
    }

    pub fn to_text(&self) -> String {
        let mut text = String::new();
        for (kind, paths) in [("pinned", &self.pinned), ("recent", &self.recent)] {
            for path in paths {
                text.push_str(&format!("{kind}\t{}\n", path.display()));
            }
        }
        if let Some(last) = &self.last {
            text.push_str(&format!("last\t{}\n", last.display()));
        }
        text
    }

    pub fn is_pinned(&self, path: &Path) -> bool {
        contains(&self.pinned, path)
    }

    /// A repository opened successfully: it goes to the top of Recent (unless
    /// pinned) and becomes the one to reopen on start.
    pub fn record_open(&mut self, path: &Path) {
        let path = normalize(path);
        if !self.is_pinned(&path) {
            self.recent.retain(|p| !same_path(p, &path));
            self.recent.insert(0, path.clone());
            self.recent.truncate(MAX_RECENT);
        }
        self.last = Some(path);
        self.save();
    }

    pub fn pin(&mut self, path: &Path) {
        if self.is_pinned(path) {
            return;
        }
        self.recent.retain(|p| !same_path(p, path));
        self.pinned.push(path.to_path_buf());
        self.save();
    }

    /// Unpinning puts the repository at the top of Recent.
    pub fn unpin(&mut self, path: &Path) {
        let Some(pos) = self.pinned.iter().position(|p| same_path(p, path)) else {
            return;
        };
        let path = self.pinned.remove(pos);
        self.recent.insert(0, path);
        self.recent.truncate(MAX_RECENT);
        self.save();
    }

    /// Remove from Recent. Pinned entries must be unpinned first. Nothing on disk is touched.
    pub fn remove(&mut self, path: &Path) {
        let before = self.recent.len();
        self.recent.retain(|p| !same_path(p, path));
        if self.recent.len() != before {
            self.save();
        }
    }

    /// The repository to open on start: the last one opened if it still
    /// exists, otherwise the first pinned or recent one that does.
    pub fn startup(&self) -> Option<PathBuf> {
        self.last.iter().chain(&self.pinned).chain(&self.recent).find(|p| p.is_dir()).cloned()
    }

    /// Write to a temporary file, then rename, so a crash never leaves half a file.
    fn save(&self) {
        let Some(file) = &self.file else {
            return;
        };
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = file.with_extension("txt.tmp");
        if std::fs::write(&tmp, self.to_text()).is_ok() {
            let _ = std::fs::rename(&tmp, file);
        }
    }
}

fn contains(list: &[PathBuf], path: &Path) -> bool {
    list.iter().any(|p| same_path(p, path))
}

/// Compare paths the way the file system does: ignoring case on Windows and
/// trailing separators everywhere.
pub fn same_path(a: &Path, b: &Path) -> bool {
    let key = |p: &Path| {
        let s = p.to_string_lossy();
        let s = s.trim_end_matches(['/', '\\']);
        if cfg!(windows) { s.replace('/', "\\").to_lowercase() } else { s.to_string() }
    };
    key(a) == key(b)
}

/// Absolute path without `.` and `..`, and without the `\\?\` prefix that
/// `canonicalize` adds on Windows.
pub fn normalize(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Folder name to show for a repository.
pub fn display_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string())
}

/// The per-user settings folder for DoGit.
pub fn settings_dir() -> Option<PathBuf> {
    let env = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        env("APPDATA").map(|d| d.join("DoGit"))
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Application Support/DoGit"))
    } else {
        env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| h.join(".config"))).map(|d| d.join("dogit"))
    }
}

/// The branch checked out in a repository, read from its `HEAD` file only:
/// the branch name, a short commit id when detached, `None` if unreadable.
pub fn current_branch(repo: &Path) -> Option<String> {
    let dot_git = repo.join(".git");
    // A worktree or submodule has a `.git` file pointing at the real folder.
    let git_dir = if dot_git.is_file() {
        let text = std::fs::read_to_string(&dot_git).ok()?;
        let target = text.trim().strip_prefix("gitdir:")?.trim();
        repo.join(target)
    } else {
        dot_git
    };
    let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let head = head.trim();
    match head.strip_prefix("ref:") {
        Some(name) => {
            let name = name.trim();
            Some(name.strip_prefix("refs/heads/").unwrap_or(name).to_string())
        }
        None if head.len() >= 8 && head.bytes().all(|b| b.is_ascii_hexdigit()) => Some(head[..8].to_string()),
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::tests_support::{git, temp_dir, temp_repo};

    fn p(s: &str) -> PathBuf {
        PathBuf::from(s)
    }

    #[test]
    fn round_trip_and_broken_lines() {
        let text = "pinned\tC:\\a\nrecent\tC:\\b\ngarbage\nrecent\t\nunknown\tC:\\x\nrecent\tC:\\c\nlast\tC:\\b\n";
        let list = RepoList::parse(text);
        assert_eq!(list.pinned, [p("C:\\a")]);
        assert_eq!(list.recent, [p("C:\\b"), p("C:\\c")]);
        assert_eq!(list.last, Some(p("C:\\b")));
        assert_eq!(RepoList::parse(&list.to_text()), list);
    }

    #[test]
    fn pin_unpin_remove_and_record_open() {
        let tmp = temp_dir();
        let file = tmp.0.join("settings").join("repos.txt");
        let mut list = RepoList::with_file(file.clone());
        let (a, b, c) = (tmp.0.join("a"), tmp.0.join("b"), tmp.0.join("c"));

        list.record_open(&a);
        list.record_open(&b);
        list.record_open(&c);
        assert_eq!(list.recent, [c.clone(), b.clone(), a.clone()]);
        list.record_open(&a);
        assert_eq!(list.recent, [a.clone(), c.clone(), b.clone()]);

        list.pin(&c);
        assert_eq!(list.pinned, std::slice::from_ref(&c));
        assert_eq!(list.recent, [a.clone(), b.clone()]);
        // Opening a pinned repository keeps it out of Recent but makes it the last one.
        list.record_open(&c);
        assert_eq!(list.recent, [a.clone(), b.clone()]);
        assert_eq!(list.last, Some(c.clone()));

        list.unpin(&c);
        assert_eq!(list.recent, [c.clone(), a.clone(), b.clone()]);
        list.remove(&a);
        assert_eq!(list.recent, [c.clone(), b.clone()]);

        // Saved after every change.
        assert_eq!(RepoList::with_file(file), list);
    }

    #[test]
    fn keeps_at_most_twenty_recent() {
        let mut list = RepoList::default();
        for i in 0..25 {
            list.record_open(&std::env::temp_dir().join(format!("r{i}")));
        }
        assert_eq!(list.recent.len(), MAX_RECENT);
        assert!(list.recent[0].ends_with("r24"));
    }

    #[test]
    fn startup_skips_missing_folders() {
        let tmp = temp_dir();
        let list = RepoList { last: Some(tmp.0.join("gone")), recent: vec![tmp.0.clone()], ..Default::default() };
        assert_eq!(list.startup(), Some(tmp.0.clone()));
        assert_eq!(RepoList::default().startup(), None);
    }

    #[test]
    fn reads_current_branch_from_head() {
        let (_tmp, repo) = temp_repo();
        assert_eq!(current_branch(&repo).as_deref(), Some("main"));
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "one"]);
        git(&repo, &["switch", "-q", "-c", "feature/x"]);
        assert_eq!(current_branch(&repo).as_deref(), Some("feature/x"));

        // A linked worktree has a `.git` file.
        let wt = repo.with_extension("wt");
        git(&repo, &["worktree", "add", "-q", "--detach", wt.to_str().unwrap()]);
        let id = git(&repo, &["rev-parse", "HEAD"]);
        assert_eq!(current_branch(&wt).as_deref(), Some(&id[..8]));
        git(&repo, &["worktree", "remove", "--force", wt.to_str().unwrap()]);

        assert_eq!(current_branch(&repo.join("nope")), None);
    }

    #[test]
    fn same_path_ignores_trailing_separator() {
        assert!(same_path(&p("/x/y/"), &p("/x/y")));
        assert!(!same_path(&p("/x/y"), &p("/x/z")));
        if cfg!(windows) {
            assert!(same_path(&p("C:\\Repo"), &p("c:/repo")));
        }
    }
}
