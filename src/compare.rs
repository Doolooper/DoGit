//! Comparing two commits, or a branch with the one checked out: the files
//! that differ, how many commits each side has that the other has not, and
//! what is said about it. UI-free.

use anyhow::Result;
use gix::ObjectId;

use crate::diff::{self, FileChange};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    /// Everything that differs between the two commits, the older first.
    Commits,
    /// What `to` has that `from` has not: `to` against where the two parted,
    /// as `git diff from...to`.
    Branch,
}

/// One side: a commit, and how it is called.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Side {
    pub id: ObjectId,
    /// A branch's name, or the commit's short hash.
    pub name: String,
}

impl Side {
    pub fn commit(id: ObjectId) -> Self {
        Self { id, name: short(id) }
    }

    pub fn named(id: ObjectId, name: impl Into<String>) -> Self {
        Self { id, name: name.into() }
    }
}

/// What was asked for: read again with the sides swapped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asked {
    pub from: Side,
    pub to: Side,
    pub way: Way,
}

impl Asked {
    pub fn swapped(&self) -> Self {
        Self { from: self.to.clone(), to: self.from.clone(), way: self.way }
    }
}

#[derive(Debug)]
pub struct Compared {
    /// As shown: two commits are put older first.
    pub asked: Asked,
    /// Where the two parted; `None` without a commit in common.
    pub base: Option<ObjectId>,
    /// Commits on `to` that `from` has not, and the other way round.
    pub ahead: usize,
    pub behind: usize,
    pub files: Vec<FileChange>,
}

pub fn read(repo: &gix::Repository, asked: Asked) -> Result<Compared> {
    let base = repo.merge_base(asked.from.id, asked.to.id)?.map(|id| id.detach());
    // The older of two commits on one line goes first, so that its changes read forwards.
    let asked = if asked.way == Way::Commits && base == Some(asked.to.id) { asked.swapped() } else { asked };
    let old = match asked.way {
        Way::Commits => Some(asked.from.id),
        Way::Branch => base,
    };
    let old_tree = match old {
        Some(id) => Some(repo.find_commit(id)?.tree()?),
        None => None,
    };
    let new_tree = repo.find_commit(asked.to.id)?.tree()?;
    let mut files = diff::tree_changes(repo, old_tree.as_ref(), &new_tree)?;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let ahead = count(repo, asked.to.id, asked.from.id)?;
    let behind = count(repo, asked.from.id, asked.to.id)?;
    Ok(Compared { asked, base, ahead, behind, files })
}

/// The commits reached from `tip` and not from `hidden`.
fn count(repo: &gix::Repository, tip: ObjectId, hidden: ObjectId) -> Result<usize> {
    let mut n = 0;
    for info in repo.rev_walk([tip]).with_hidden([hidden]).all()? {
        info?;
        n += 1;
    }
    Ok(n)
}

fn short(id: ObjectId) -> String {
    id.to_hex_with_len(8).to_string()
}

fn commits(n: usize) -> String {
    format!("{n} commit{}", if n == 1 { "" } else { "s" })
}

impl Compared {
    /// "main → feature".
    pub fn title(&self) -> String {
        let Asked { from, to, way } = &self.asked;
        match way {
            Way::Commits => format!("{} → {}", from.name, to.name),
            Way::Branch => format!("What {} has that {} has not", to.name, from.name),
        }
    }

    /// How far apart they are, and what the files are against.
    pub fn about(&self) -> String {
        let Asked { from, to, way } = &self.asked;
        let (ahead, behind) = (self.ahead, self.behind);
        match way {
            Way::Commits if behind == 0 => format!("{} from {} to {}.", commits(ahead), from.name, to.name),
            Way::Commits => format!("They parted: {} on {}, {} on {}. All that differs is shown.", commits(behind), from.name, commits(ahead), to.name),
            Way::Branch if ahead == 0 => format!("{} has nothing that {} has not.", to.name, from.name),
            Way::Branch => {
                let since = match self.base {
                    Some(base) => format!(", against {} where they parted", short(base)),
                    None => String::new(),
                };
                let mut about = format!("{} on {} that {} has not{since}.", commits(ahead), to.name, from.name);
                if behind > 0 {
                    about += &format!(" {} on {} since are left out.", commits(behind), from.name);
                }
                about
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::tests_support::{git, temp_repo};

    fn id(repo: &std::path::Path, rev: &str) -> ObjectId {
        git(repo, &["rev-parse", rev]).trim().parse().unwrap()
    }

    fn paths(compared: &Compared) -> Vec<&str> {
        compared.files.iter().map(|file| file.path.as_str()).collect()
    }

    /// main and topic part after "base": main changes ours.txt twice, topic
    /// changes theirs.txt three times.
    fn parted() -> (crate::worktree::tests_support::TempDir, std::path::PathBuf) {
        let (tmp, repo) = temp_repo();
        let commit = |file: &str, text: &str| {
            std::fs::write(repo.join(file), text).unwrap();
            git(&repo, &["add", "-A"]);
            git(&repo, &["commit", "-q", "-m", text]);
        };
        commit("base.txt", "base");
        git(&repo, &["switch", "-q", "-c", "topic"]);
        for i in 0..3 {
            commit("theirs.txt", &format!("theirs {i}"));
        }
        git(&repo, &["switch", "-q", "main"]);
        for i in 0..2 {
            commit("ours.txt", &format!("ours {i}"));
        }
        (tmp, repo)
    }

    #[test]
    fn a_branch_against_the_current_one_shows_only_its_own() {
        let (_tmp, repo) = parted();
        let handle = gix::open(&repo).unwrap();
        let asked = Asked { from: Side::named(id(&repo, "main"), "main"), to: Side::named(id(&repo, "topic"), "topic"), way: Way::Branch };
        let compared = read(&handle, asked.clone()).unwrap();
        assert_eq!(paths(&compared), ["theirs.txt"]);
        assert_eq!((compared.ahead, compared.behind), (3, 2));
        assert_eq!(compared.base, Some(id(&repo, "main~2")));
        assert_eq!(compared.title(), "What topic has that main has not");
        let base = short(id(&repo, "main~2"));
        assert_eq!(compared.about(), format!("3 commits on topic that main has not, against {base} where they parted. 2 commits on main since are left out."));
        // The other way round.
        let back = read(&handle, asked.swapped()).unwrap();
        assert_eq!(paths(&back), ["ours.txt"]);
        assert_eq!((back.ahead, back.behind), (2, 3));
        // A branch that is behind has nothing of its own.
        let behind = Asked { from: Side::named(id(&repo, "main"), "main"), to: Side::named(id(&repo, "main~1"), "old"), way: Way::Branch };
        let compared = read(&handle, behind).unwrap();
        assert!(compared.files.is_empty());
        assert_eq!(compared.about(), "old has nothing that main has not.");
    }

    #[test]
    fn two_commits_show_all_that_differs_older_first() {
        let (_tmp, repo) = parted();
        let handle = gix::open(&repo).unwrap();
        let (new, old) = (id(&repo, "main"), id(&repo, "main~2"));
        // Asked newer first, shown older first.
        let compared = read(&handle, Asked { from: Side::commit(new), to: Side::commit(old), way: Way::Commits }).unwrap();
        assert_eq!((compared.asked.from.id, compared.asked.to.id), (old, new));
        assert_eq!(paths(&compared), ["ours.txt"]);
        assert_eq!(compared.files[0].kind, diff::ChangeKind::Added);
        assert_eq!(compared.title(), format!("{} → {}", short(old), short(new)));
        assert_eq!(compared.about(), format!("2 commits from {} to {}.", short(old), short(new)));
        // Across branches: both sides' files.
        let compared = read(&handle, Asked { from: Side::named(id(&repo, "main"), "main"), to: Side::named(id(&repo, "topic"), "topic"), way: Way::Commits }).unwrap();
        assert_eq!(paths(&compared), ["ours.txt", "theirs.txt"]);
        assert_eq!(compared.about(), "They parted: 2 commits on main, 3 commits on topic. All that differs is shown.");
    }
}
