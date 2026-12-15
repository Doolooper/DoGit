//! Watch the open repository's `.git` folder, so commits, checkouts,
//! fetches and `git add` made in a terminal or editor show up without F5.
//!
//! Watched: the git folder itself (not recursively: `HEAD`, `index`,
//! `packed-refs`) and `refs/` (recursively). For a linked worktree the
//! branches live in the common git folder, so that is watched too.
//! Working files are not watched (a build would fire it constantly); their
//! changes still show when DoGit gets focus, as before.
//!
//! Git writes `name.lock` and renames it over `name`, often a burst of them
//! per command; events are collected until the folder has been quiet for
//! `QUIET` (or `MAX_WAIT` has passed), then the app is told once. The
//! classification and the waiting are plain code with tests.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use notify::{RecommendedWatcher, RecursiveMode, Watcher};

/// Act once nothing has changed for this long.
pub const QUIET: Duration = Duration::from_millis(300);
/// ...but no later than this after the first change (a long fetch).
const MAX_WAIT: Duration = Duration::from_secs(2);

/// What needs reading again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// Branches, tags or HEAD moved: reload the history (and the status).
    pub history: bool,
    /// The index changed: re-read the working-copy status.
    pub status: bool,
    /// `refs/stash` moved: re-read the stash list (and the status).
    pub stash: bool,
}

impl Changes {
    const BOTH: Changes = Changes { history: true, status: true, stash: false };

    fn any(self) -> bool {
        self.history || self.status || self.stash
    }

    fn or(self, other: Changes) -> Changes {
        Changes { history: self.history || other.history, status: self.status || other.status, stash: self.stash || other.stash }
    }
}

/// The folders of a repository that matter here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitDirs {
    /// This worktree's git folder: `HEAD`, `index`.
    pub git_dir: PathBuf,
    /// Shared by all worktrees: `refs/`, `packed-refs`. The same as
    /// `git_dir` except in a linked worktree.
    pub common_dir: PathBuf,
}

impl GitDirs {
    /// The folders of `repo`, resolved the way the system reports changes
    /// (on macOS `/var` is really `/private/var`).
    pub fn of(repo: &gix::Repository) -> GitDirs {
        let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        GitDirs { git_dir: real(repo.git_dir()), common_dir: real(repo.common_dir()) }
    }
}

/// What a change to `path` means.
fn classify(path: &Path, dirs: &GitDirs) -> Changes {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return Changes::default();
    };
    if name.ends_with(".lock") {
        return Changes::default(); // the rename to the real name follows
    }
    let refs = dirs.common_dir.join("refs");
    if path == refs.join("stash") {
        // Stashes are not in the history; stashing does change the working copy.
        Changes { history: false, status: true, stash: true }
    } else if path == dirs.git_dir.join("HEAD") || path == dirs.common_dir.join("packed-refs") || path.starts_with(&refs) {
        Changes::BOTH
    } else if path == dirs.git_dir.join("index")
        || ["MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD", "rebase-merge", "rebase-apply"].iter().any(|n| path == dirs.git_dir.join(n))
    {
        // The index, or a merge, cherry-pick, revert or rebase starting or ending.
        Changes { history: false, status: true, stash: false }
    } else {
        Changes::default() // objects, logs, FETCH_HEAD, COMMIT_EDITMSG, ...
    }
}

/// What the app should do now.
#[derive(Debug, PartialEq, Eq)]
pub enum Poll {
    Idle,
    /// Changes are waiting: look again after this long.
    Wait(Duration),
    Ready(Changes),
}

/// Collects changes until the folder is quiet.
#[derive(Debug, Default)]
struct Pending {
    changes: Changes,
    first: Option<Instant>,
    last: Option<Instant>,
}

impl Pending {
    fn note(&mut self, changes: Changes, now: Instant) {
        if !changes.any() {
            return;
        }
        self.changes = self.changes.or(changes);
        self.first.get_or_insert(now);
        self.last = Some(now);
    }

    /// `can_act`: false while the app is busy (loading, its own git command);
    /// changes then wait for it.
    fn take(&mut self, now: Instant, can_act: bool) -> Poll {
        let (Some(first), Some(last)) = (self.first, self.last) else {
            return Poll::Idle;
        };
        let due = (last + QUIET).min(first + MAX_WAIT);
        if !can_act {
            return Poll::Wait(QUIET);
        }
        if now < due {
            return Poll::Wait(due - now);
        }
        let changes = self.changes;
        *self = Pending::default();
        Poll::Ready(changes)
    }
}

/// Watches one repository while it is open; dropping it stops watching.
pub struct RepoWatcher {
    _watcher: RecommendedWatcher,
    pending: Arc<Mutex<Pending>>,
    dirs: GitDirs,
}

impl RepoWatcher {
    /// Start watching. `wake` is called (on the watcher's thread) after a
    /// change, with how long to wait before polling; the app passes egui's
    /// `request_repaint_after`, which also reaches `App::logic` while hidden.
    /// `None` if the system refuses (then F5 and focus still work).
    pub fn new(dirs: GitDirs, wake: impl Fn(Duration) + Send + 'static) -> Option<RepoWatcher> {
        let pending = Arc::new(Mutex::new(Pending::default()));
        let shared = Arc::clone(&pending);
        let handler_dirs = dirs.clone();
        let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            let Ok(event) = event else { return };
            if event.kind.is_access() {
                return;
            }
            let changes = if event.need_rescan() {
                Changes::BOTH // the system dropped events: assume anything changed
            } else {
                event.paths.iter().fold(Changes::default(), |acc, path| acc.or(classify(path, &handler_dirs)))
            };
            if changes.any() {
                if let Ok(mut pending) = shared.lock() {
                    pending.note(changes, Instant::now());
                }
                wake(QUIET);
            }
        })
        .ok()?;
        watcher.watch(&dirs.git_dir, RecursiveMode::NonRecursive).ok()?;
        if dirs.common_dir != dirs.git_dir {
            watcher.watch(&dirs.common_dir, RecursiveMode::NonRecursive).ok()?;
        }
        let refs = dirs.common_dir.join("refs");
        if refs.is_dir() {
            watcher.watch(&refs, RecursiveMode::Recursive).ok()?;
        }
        Some(RepoWatcher { _watcher: watcher, pending, dirs })
    }

    pub fn dirs(&self) -> &GitDirs {
        &self.dirs
    }

    pub fn poll(&self, can_act: bool) -> Poll {
        self.pending.lock().map_or(Poll::Idle, |mut pending| pending.take(Instant::now(), can_act))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::tests_support::{git, temp_repo};

    fn dirs(git: &str, common: &str) -> GitDirs {
        GitDirs { git_dir: PathBuf::from(git), common_dir: PathBuf::from(common) }
    }

    #[test]
    fn classifies_git_files() {
        let d = dirs("/r/.git", "/r/.git");
        let history = Changes::BOTH;
        let status = Changes { history: false, status: true, stash: false };
        let none = Changes::default();
        assert_eq!(classify(Path::new("/r/.git/HEAD"), &d), history);
        assert_eq!(classify(Path::new("/r/.git/packed-refs"), &d), history);
        assert_eq!(classify(Path::new("/r/.git/refs/heads/feature/x"), &d), history);
        assert_eq!(classify(Path::new("/r/.git/refs/remotes/origin/main"), &d), history);
        assert_eq!(classify(Path::new("/r/.git/index"), &d), status);
        assert_eq!(classify(Path::new("/r/.git/MERGE_HEAD"), &d), status);
        assert_eq!(classify(Path::new("/r/.git/rebase-merge"), &d), status);
        assert_eq!(classify(Path::new("/r/.git/refs/stash"), &d), Changes { history: false, status: true, stash: true });
        assert_eq!(classify(Path::new("/r/.git/index.lock"), &d), none);
        assert_eq!(classify(Path::new("/r/.git/refs/heads/main.lock"), &d), none);
        assert_eq!(classify(Path::new("/r/.git/FETCH_HEAD"), &d), none);
        assert_eq!(classify(Path::new("/r/.git/objects/ab/cdef"), &d), none);
        assert_eq!(classify(Path::new("/r/.git/logs/HEAD"), &d), none);
    }

    #[test]
    fn linked_worktree_branches_are_in_the_common_dir() {
        let d = dirs("/r/.git/worktrees/wt", "/r/.git");
        assert_eq!(classify(Path::new("/r/.git/worktrees/wt/HEAD"), &d), Changes::BOTH);
        assert!(classify(Path::new("/r/.git/worktrees/wt/index"), &d).status);
        assert_eq!(classify(Path::new("/r/.git/refs/heads/main"), &d), Changes::BOTH);
        // The main worktree's HEAD and index are not ours.
        assert_eq!(classify(Path::new("/r/.git/HEAD"), &d), Changes::default());
        assert_eq!(classify(Path::new("/r/.git/index"), &d), Changes::default());
    }

    #[test]
    fn waits_for_quiet_and_for_the_app() {
        let start = Instant::now();
        let ms = |n| start + Duration::from_millis(n);
        let status = Changes { history: false, status: true, stash: false };
        let mut p = Pending::default();
        assert_eq!(p.take(ms(0), true), Poll::Idle);
        p.note(Changes::default(), ms(0));
        assert_eq!(p.take(ms(0), true), Poll::Idle);

        p.note(status, ms(0));
        p.note(Changes::BOTH, ms(100));
        assert_eq!(p.take(ms(200), true), Poll::Wait(Duration::from_millis(200)));
        assert_eq!(p.take(ms(500), false), Poll::Wait(QUIET)); // busy: keep them
        assert_eq!(p.take(ms(500), true), Poll::Ready(Changes::BOTH));
        assert_eq!(p.take(ms(600), true), Poll::Idle);

        // A steady stream of changes is still reported after MAX_WAIT.
        for n in 0..30 {
            p.note(status, ms(1000 + n * 100));
        }
        assert_eq!(p.take(ms(3100), true), Poll::Ready(status));
    }

    /// A commit and a branch made with the git CLI reach the watcher.
    #[test]
    fn sees_git_commands() {
        let (_tmp, dir) = temp_repo();
        let dir = dir.as_path();
        git(dir, &["commit", "--allow-empty", "-m", "first"]);
        let git_dir = dir.join(".git").canonicalize().unwrap();
        let dirs = GitDirs { git_dir: git_dir.clone(), common_dir: git_dir };
        let (tx, rx) = std::sync::mpsc::channel();
        let watcher = RepoWatcher::new(dirs, move |_| {
            let _ = tx.send(());
        })
        .expect("watcher starts");
        std::thread::sleep(Duration::from_millis(200)); // let the watch settle (FSEvents)

        git(dir, &["branch", "topic"]);
        rx.recv_timeout(Duration::from_secs(5)).expect("branch noticed");
        std::thread::sleep(QUIET + Duration::from_millis(100));
        assert!(matches!(watcher.poll(true), Poll::Ready(c) if c.history));
    }
}
