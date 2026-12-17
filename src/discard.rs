//! Discarding changes that are not staged: a changed file goes back to what is
//! staged of it, or else committed, and a new one is deleted. What is asked
//! before, and the git commands. No UI code here.

use std::path::Path;

use anyhow::Result;

use crate::diff::ChangeKind;
use crate::worktree::{StatusEntry, WorkingStatus, pathspecs, run_git};

/// The files to discard the changes of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Discard(Vec<StatusEntry>);

/// What is asked before it is done.
#[derive(Debug, PartialEq, Eq)]
pub struct Question {
    pub title: &'static str,
    pub text: String,
    pub confirm: &'static str,
}

/// Git has no copy of it: untracked, or known by name only (`git add -N`).
pub fn is_new(entry: &StatusEntry) -> bool {
    entry.untracked || matches!(entry.unstaged, Some(ChangeKind::Added | ChangeKind::Renamed | ChangeKind::Copied))
}

/// "a.txt", or "3 files" (`what` is "files").
fn name(entries: &[&StatusEntry], what: &str) -> String {
    match entries {
        [one] => one.path.clone(),
        more => format!("{} {what}", more.len()),
    }
}

impl Discard {
    /// `None` when nothing can be discarded. A repository inside this one is
    /// left alone: its changes are its own.
    pub fn new(entries: impl IntoIterator<Item = StatusEntry>) -> Option<Self> {
        let entries: Vec<_> = entries.into_iter().filter(|e| e.is_unstaged() && !e.nested).collect();
        (!entries.is_empty()).then_some(Self(entries))
    }

    /// The same files as they are in `status`, without those that changed into
    /// something that was not asked about.
    pub fn still_in(&self, status: &WorkingStatus) -> Option<Self> {
        Self::new(status.unstaged().filter(|now| self.0.iter().any(|e| e.path == now.path && is_new(e) == is_new(now))).cloned())
    }

    fn split(&self) -> (Vec<&StatusEntry>, Vec<&StatusEntry>) {
        self.0.iter().partition(|e| is_new(e))
    }

    pub fn question(&self) -> Question {
        let (new, changed) = self.split();
        let staged = if changed.iter().any(|e| e.is_staged()) { " What is staged stays." } else { "" };
        let (title, text, confirm) = match (new.len(), changed.len()) {
            (_, 0) => {
                let copy = if new.len() == 1 { "It is new: git has no copy of it." } else { "Git has no copy of them." };
                ("Delete", format!("Delete {}? {copy}", name(&new, "new files")), "Delete")
            }
            (0, _) => ("Discard changes", format!("Discard the changes to {}?{staged}", name(&changed, "files")), "Discard"),
            _ => {
                let text = format!("Discard the changes to {} and delete {}?{staged}", name(&changed, "files"), name(&new, "new files"));
                ("Discard changes", text, "Discard")
            }
        };
        Question { title, text: format!("{text} This cannot be undone."), confirm }
    }

    /// What it says when done.
    pub fn done(&self) -> String {
        let (new, changed) = self.split();
        match (new.len(), changed.len()) {
            (_, 0) => format!("Deleted {}", name(&new, "new files")),
            (0, _) => format!("Discarded the changes to {}", name(&changed, "files")),
            _ => format!("Discarded the changes to {} and deleted {}", name(&changed, "files"), name(&new, "new files")),
        }
    }

    pub fn run(&self, repo: &Path) -> Result<()> {
        let paths = |pick: &dyn Fn(&StatusEntry) -> Option<&String>| -> Vec<String> { self.0.iter().filter_map(pick).cloned().collect() };
        let by_name_only = |e: &&StatusEntry| is_new(e) && !e.untracked;

        // A file moved by hand whose new name git knows: the old one comes back.
        let moved = |e: &StatusEntry| e.unstaged == Some(ChangeKind::Renamed);
        let mut back = paths(&|e| (!is_new(e)).then_some(&e.path));
        back.extend(self.0.iter().filter(|e| moved(e)).filter_map(|e| e.orig_path.clone()));
        if !back.is_empty() {
            run_git(repo, &["restore", "--worktree", "--pathspec-from-file=-", "--pathspec-file-nul"], Some(&pathspecs(&back)))?;
        }
        let named = paths(&|e| Some(e).filter(by_name_only).map(|e| &e.path));
        if !named.is_empty() {
            run_git(repo, &["rm", "-f", "-q", "--pathspec-from-file=-", "--pathspec-file-nul"], Some(&pathspecs(&named)))?;
        }
        // Git deletes only what is untracked still. `clean` reads no list of
        // paths, so in parts: Windows takes 32,767 characters on a command line.
        let untracked = paths(&|e| e.untracked.then_some(&e.path));
        for part in parts(&untracked, 20_000) {
            let specs: Vec<String> = part.iter().map(|path| format!(":(literal){path}")).collect();
            let mut args = vec!["clean", "-f", "-q", "--"];
            args.extend(specs.iter().map(String::as_str));
            run_git(repo, &args, None)?;
        }
        // It leaves the folders. Only empty ones can be removed this way.
        for path in &untracked {
            for folder in Path::new(path).ancestors().skip(1).filter(|folder| !folder.as_os_str().is_empty()) {
                if std::fs::remove_dir(repo.join(folder)).is_err() {
                    break;
                }
            }
        }
        Ok(())
    }
}

/// `paths` in groups of at most `most` bytes, or of one path that is longer.
fn parts(paths: &[String], most: usize) -> Vec<&[String]> {
    // With the `:(literal)`, quotes and space each gets.
    let size = |path: &String| path.len() + 13;
    let (mut out, mut start, mut total) = (Vec::new(), 0, 0);
    for (i, path) in paths.iter().enumerate() {
        if total + size(path) > most && i > start {
            out.push(&paths[start..i]);
            (start, total) = (i, 0);
        }
        total += size(path);
    }
    if start < paths.len() {
        out.push(&paths[start..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::{self, parse_status, tests_support::{git, temp_repo}};

    fn of(status: &str) -> Discard {
        Discard::new(parse_status(status).entries).unwrap()
    }

    const CHANGED: &str = "1 .M N... 100644 100644 100644 a b a.txt\0";
    const BOTH: &str = "1 MM N... 100644 100644 100644 a b b.txt\0";

    #[test]
    fn asks_about_what_is_lost() {
        let text = |status: &str| of(status).question().text;
        assert_eq!(text(CHANGED), "Discard the changes to a.txt? This cannot be undone.");
        assert_eq!(text(BOTH), "Discard the changes to b.txt? What is staged stays. This cannot be undone.");
        assert_eq!(text("? n.txt\0"), "Delete n.txt? It is new: git has no copy of it. This cannot be undone.");
        assert_eq!(text("? m.txt\0? n.txt\0"), "Delete 2 new files? Git has no copy of them. This cannot be undone.");
        let all = format!("{CHANGED}{BOTH}? m.txt\0? n.txt\0");
        assert_eq!(text(&all), "Discard the changes to 2 files and delete 2 new files? What is staged stays. This cannot be undone.");
        assert_eq!((of("? n.txt\0").question().confirm, of(&all).question().confirm), ("Delete", "Discard"));
        assert_eq!(of(&all).done(), "Discarded the changes to 2 files and deleted 2 new files");
    }

    #[test]
    fn leaves_other_repositories_and_staged_files_alone() {
        let sub = "1 .M S.M. 160000 160000 160000 a b sub\0";
        assert_eq!(Discard::new(parse_status(&format!("? nested/\0{sub}1 M. N... 100644 100644 100644 a b a.txt\0")).entries), None);
    }

    /// What was asked about one kind of change is not an answer about another.
    #[test]
    fn a_file_that_became_something_else_is_dropped() {
        let asked = of(&format!("{CHANGED}? n.txt\0"));
        assert_eq!(asked.still_in(&parse_status(&format!("{CHANGED}? n.txt\0? later.txt\0"))), Some(asked.clone()));
        assert_eq!(asked.still_in(&parse_status("? a.txt\0? n.txt\0")), Some(of("? n.txt\0")));
        assert_eq!(asked.still_in(&parse_status("")), None);
    }

    #[test]
    fn long_lists_are_cut() {
        let paths: Vec<String> = (0..5).map(|i| format!("{i}234567")).collect(); // 20 each
        assert_eq!(parts(&paths, 40).iter().map(|part| part.len()).collect::<Vec<_>>(), [2, 2, 1]);
        assert_eq!(parts(&paths, 5).len(), 5);
        assert!(parts(&[], 40).is_empty());
    }

    #[test]
    fn puts_files_back_and_deletes_new_ones() {
        let (_tmp, repo) = temp_repo();
        let write = |file: &str, text: &str| {
            std::fs::create_dir_all(repo.join(file).parent().unwrap()).unwrap();
            std::fs::write(repo.join(file), text).unwrap();
        };
        let read = |file: &str| std::fs::read_to_string(repo.join(file)).ok();
        for file in ["a.txt", "b.txt", "gone.txt", "moved.txt", "kept.txt", "src/old.rs"] {
            write(file, &format!("{file}\n"));
        }
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-q", "-m", "first"]);
        write("a.txt", "changed\n");
        write("b.txt", "staged\n");
        git(&repo, &["add", "b.txt"]);
        write("b.txt", "changed after\n");
        write("kept.txt", "changed\n");
        std::fs::remove_file(repo.join("gone.txt")).unwrap();
        // Names that are patterns, folders of new files, and names only.
        for file in ["[a].txt", "new/deep/n.txt", "new/deep/m.txt", "src/new.rs", "other.txt", "named.txt"] {
            write(file, "new\n");
        }
        std::fs::rename(repo.join("moved.txt"), repo.join("to.txt")).unwrap();
        git(&repo, &["add", "-N", "named.txt", "to.txt"]);
        git(&repo, &["init", "-q", "nested"]);

        let status = worktree::status(&repo).unwrap();
        let wanted = |e: &StatusEntry| e.path != "kept.txt" && e.path != "other.txt";
        Discard::new(status.unstaged().filter(|e| wanted(e)).cloned()).unwrap().run(&repo).unwrap();

        let status = worktree::status(&repo).unwrap();
        let left: Vec<&str> = status.entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(left, ["b.txt", "kept.txt", "nested/", "other.txt"]);
        assert_eq!(read("a.txt").as_deref(), Some("a.txt\n"));
        assert_eq!(read("b.txt").as_deref(), Some("staged\n"), "what is staged stays");
        assert_eq!((read("gone.txt").as_deref(), read("moved.txt").as_deref()), (Some("gone.txt\n"), Some("moved.txt\n")));
        assert_eq!((read("[a].txt"), read("named.txt"), read("to.txt"), read("src/new.rs")), (None, None, None, None));
        assert_eq!((read("kept.txt").as_deref(), read("other.txt").as_deref()), (Some("changed\n"), Some("new\n")));
        assert!(!repo.join("new").exists() && repo.join("src/old.rs").exists() && repo.join("nested/.git").exists());
    }
}
