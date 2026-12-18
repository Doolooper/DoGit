//! Interactive rebase: the commits of the current branch after a chosen
//! one, what to do with each (keep, squash into the one before, drop, a new
//! message, another place), and git's `rebase -i` run with that list. Git
//! is given the list through `sequence.editor`, and new messages through
//! `exec git commit --amend` lines, so no editor opens; when it stops on
//! conflicts, Changes takes it from there. UI-free.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};

use crate::conflicts;
use crate::worktree::{probe_git, run_git};

/// What becomes of one commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Pick,
    /// Into the commit above it, the two messages joined.
    Squash,
    /// Into the commit above it, keeping that one's message.
    Fixup,
    Drop,
}

impl Step {
    pub const ALL: [Step; 4] = [Step::Pick, Step::Squash, Step::Fixup, Step::Drop];

    pub fn name(self) -> &'static str {
        match self {
            Step::Pick => "pick",
            Step::Squash => "squash",
            Step::Fixup => "fixup",
            Step::Drop => "drop",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub id: String,
    pub short: String,
    /// The commit's message as it is.
    pub message: String,
    pub step: Step,
    /// A new message for it, when it was changed.
    pub new_message: Option<String>,
}

impl Item {
    /// The first line of the message it will have.
    pub fn summary(&self) -> &str {
        self.new_message.as_deref().unwrap_or(&self.message).lines().next().unwrap_or("")
    }
}

/// The commits after `base`, oldest first, and what to do with them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    base: String,
    pub base_short: String,
    /// The branch checked out; `None` on a detached HEAD.
    pub branch: Option<String>,
    pub items: Vec<Item>,
    /// The order they were read in, by id.
    first_order: Vec<String>,
}

/// How it went, when git did not refuse.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rebased {
    Done,
    /// It stopped on conflicts, or a new message was refused (by a hook):
    /// the rebase is in progress.
    Stopped,
}

impl Plan {
    /// The commits of HEAD after `base` (a commit id).
    pub fn read(repo: &Path, base: &str) -> Result<Self> {
        let base_short = run_git(repo, &["rev-parse", "--short", base], None)?.trim().to_string();
        if probe_git(repo, &["merge-base", "--is-ancestor", base, "HEAD"]).is_err() {
            bail!("{base_short} is not on the current branch: pick one of its commits to rebase the commits after it.");
        }
        let range = format!("{base}..HEAD");
        if !run_git(repo, &["rev-list", "--merges", &range], None)?.trim().is_empty() {
            bail!("There are merge commits after {base_short}: an interactive rebase would flatten them. Pick a commit after the last merge.");
        }
        let log = run_git(repo, &["log", "--reverse", "--format=%H%x00%h%x00%B%x1e", &range], None)?;
        let items: Vec<Item> = log
            .split('\u{1e}')
            .filter_map(|record| {
                let mut parts = record.trim_start_matches('\n').splitn(3, '\0');
                let (id, short, message) = (parts.next()?, parts.next()?, parts.next()?);
                Some(Item { id: id.into(), short: short.into(), message: message.trim_end().into(), step: Step::Pick, new_message: None })
            })
            .collect();
        if items.is_empty() {
            bail!("{base_short} is the last commit: there is nothing after it to rebase.");
        }
        let branch = probe_git(repo, &["symbolic-ref", "--short", "-q", "HEAD"]).ok().map(|out| out.trim().to_string()).filter(|name| !name.is_empty());
        let first_order = items.iter().map(|item| item.id.clone()).collect();
        Ok(Self { base: base.into(), base_short, branch, items, first_order })
    }

    pub fn set_step(&mut self, i: usize, step: Step) {
        if let Some(item) = self.items.get_mut(i) {
            item.step = step;
        }
    }

    /// Give it a new message; its own one again takes the change back.
    pub fn set_message(&mut self, i: usize, text: &str) {
        if let Some(item) = self.items.get_mut(i) {
            let text = text.trim_end();
            item.new_message = (text != item.message && !text.trim().is_empty()).then(|| text.to_string());
        }
    }

    /// Move item `i` up (`by` < 0) or down; where it lands, or `i`.
    pub fn move_item(&mut self, i: usize, by: isize) -> usize {
        let Some(to) = i.checked_add_signed(by).filter(|&to| to < self.items.len() && i < self.items.len()) else { return i };
        let item = self.items.remove(i);
        self.items.insert(to, item);
        to
    }

    /// Nothing would change.
    pub fn is_unchanged(&self) -> bool {
        self.items.iter().all(|item| item.step == Step::Pick && item.new_message.is_none())
            && self.items.iter().map(|item| &item.id).eq(self.first_order.iter())
    }

    /// Why it cannot run as it is.
    pub fn problem(&self) -> Option<String> {
        let kept = self.items.iter().find(|item| item.step != Step::Drop)?;
        if matches!(kept.step, Step::Squash | Step::Fixup) {
            return Some(format!("{} has no commit above it to go into: the first commit kept cannot be a {}.", kept.short, kept.step.name()));
        }
        None
    }

    /// What will happen, in a few words.
    pub fn summary(&self) -> String {
        let count = |step: Step| self.items.iter().filter(|item| item.step == step).count();
        let reworded = self.items.iter().filter(|item| item.step != Step::Drop && item.new_message.is_some()).count();
        let moved = !self.items.iter().map(|item| &item.id).eq(self.first_order.iter());
        let mut parts = Vec::new();
        for (n, what) in [(count(Step::Squash) + count(Step::Fixup), "joined to the one above"), (count(Step::Drop), "dropped"), (reworded, "with a new message")] {
            if n > 0 {
                parts.push(format!("{n} {what}"));
            }
        }
        if moved {
            parts.push("in a new order".into());
        }
        let kept = self.items.len() - count(Step::Drop);
        let commits = if kept == 1 { "commit".to_string() } else { "commits".to_string() };
        let made = format!("{kept} {commits} made again on {}", self.base_short);
        if parts.is_empty() { made } else { format!("{made}: {}", parts.join(", ")) }
    }

    /// Git's todo list; the new messages are files in `messages`, named by
    /// the item's place.
    fn todo(&self, messages: &Path) -> String {
        let mut out = String::new();
        for (i, item) in self.items.iter().enumerate() {
            out += &format!("{} {}\n", item.step.name(), item.id);
            if item.step != Step::Drop && item.new_message.is_some() {
                out += &format!("exec git commit --amend --allow-empty --quiet -F {}\n", quoted(&messages.join(format!("{i}.txt"))));
            }
        }
        out
    }

    /// Run it; git's error, unless it stopped with the rebase in progress.
    pub fn run(&self, repo: &Path) -> Result<Rebased> {
        if let Some(problem) = self.problem() {
            bail!(problem);
        }
        let folder = work_folder(repo)?;
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder)?;
        for (i, item) in self.items.iter().enumerate() {
            if let Some(message) = &item.new_message {
                std::fs::write(folder.join(format!("{i}.txt")), format!("{message}\n"))?;
            }
        }
        let todo = folder.join("todo");
        std::fs::write(&todo, self.todo(&folder))?;
        // Git runs the editor as `sh -c '<editor> "$@"'`: this copies our list
        // over git's with the shell's own commands only.
        let editor = format!("sequence.editor=f() {{ while IFS= read -r l || [ -n \"$l\" ]; do printf '%s\\n' \"$l\"; done < {} > \"$1\"; }}; f", quoted(&todo));
        let args = ["-c", &editor, "-c", "core.editor=true", "rebase", "-i", "--no-autosquash", &self.base];
        match run_git(repo, &args, None) {
            Ok(_) => {
                let _ = std::fs::remove_dir_all(&folder);
                Ok(Rebased::Done)
            }
            Err(error) => {
                let stopped = gix::open(repo).ok().and_then(|repo| conflicts::in_progress(&repo)).is_some();
                if stopped {
                    Ok(Rebased::Stopped)
                } else {
                    let _ = std::fs::remove_dir_all(&folder);
                    Err(error)
                }
            }
        }
    }
}

/// Where the list and the new messages are kept while the rebase runs: in
/// the repository's git folder, as a stop may take a while.
fn work_folder(repo: &Path) -> Result<PathBuf> {
    let git_dir = run_git(repo, &["rev-parse", "--absolute-git-dir"], None)?;
    Ok(PathBuf::from(git_dir.trim()).join("dogit-rebase"))
}

/// A path for git's shell, in single quotes, with forward slashes.
fn quoted(path: &Path) -> String {
    format!("'{}'", path.to_string_lossy().replace('\\', "/").replace('\'', r"'\''"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::tests_support::{git, temp_repo};

    /// "base", then commits "one" to "four", each adding its own file.
    fn four() -> (crate::worktree::tests_support::TempDir, PathBuf, String) {
        let (tmp, repo) = temp_repo();
        let commit = |file: &str, message: &str| {
            std::fs::write(repo.join(file), message).unwrap();
            git(&repo, &["add", "-A"]);
            git(&repo, &["commit", "-q", "-m", message]);
        };
        commit("base.txt", "base");
        let base = git(&repo, &["rev-parse", "HEAD"]).trim().to_string();
        for name in ["one", "two", "three", "four"] {
            commit(&format!("{name}.txt"), name);
        }
        (tmp, repo, base)
    }

    fn subjects(repo: &Path) -> String {
        git(repo, &["log", "--format=%s", "--reverse"]).trim().replace('\n', " ")
    }

    #[test]
    fn reads_the_commits_after_one() {
        let (_tmp, repo, base) = four();
        let plan = Plan::read(&repo, &base).unwrap();
        assert_eq!(plan.items.iter().map(Item::summary).collect::<Vec<_>>(), ["one", "two", "three", "four"]);
        assert_eq!(plan.branch.as_deref(), Some("main"));
        assert!(plan.is_unchanged() && plan.problem().is_none());
        assert_eq!(plan.summary(), format!("4 commits made again on {}", plan.base_short));
        // The last commit has nothing after it; a commit of another branch is refused.
        let head = git(&repo, &["rev-parse", "HEAD"]).trim().to_string();
        assert!(Plan::read(&repo, &head).unwrap_err().to_string().contains("nothing after it"));
        git(&repo, &["switch", "-q", "-c", "side", &base]);
        std::fs::write(repo.join("side.txt"), "side").unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "side"]);
        let side = git(&repo, &["rev-parse", "HEAD"]).trim().to_string();
        git(&repo, &["switch", "-q", "main"]);
        assert!(Plan::read(&repo, &side).unwrap_err().to_string().contains("is not on the current branch"));
        // Merges after it.
        git(&repo, &["merge", "-q", "--no-ff", "--no-edit", "side"]);
        assert!(Plan::read(&repo, &base).unwrap_err().to_string().contains("merge commits"));
    }

    #[test]
    fn plans_and_says_what_happens() {
        let (_tmp, repo, base) = four();
        let mut plan = Plan::read(&repo, &base).unwrap();
        assert_eq!(plan.move_item(3, -1), 2);
        assert_eq!(plan.move_item(0, -1), 0, "the top stays");
        plan.set_step(1, Step::Fixup);
        plan.set_step(0, Step::Drop);
        plan.set_message(2, "four, better");
        assert!(!plan.is_unchanged());
        assert_eq!(plan.summary(), format!("3 commits made again on {}: 1 joined to the one above, 1 dropped, 1 with a new message, in a new order", plan.base_short));
        // Dropped "one": "two" is the first kept, and cannot be a fixup.
        assert!(plan.problem().unwrap().contains("first commit kept cannot be a fixup"));
        // Its own message again is no change.
        plan.set_message(2, "four\n");
        assert_eq!(plan.items[2].new_message, None);
    }

    #[test]
    fn runs_the_plan() {
        let (_tmp, repo, base) = four();
        let mut plan = Plan::read(&repo, &base).unwrap();
        plan.move_item(3, -2);
        plan.set_step(2, Step::Squash);
        plan.set_step(3, Step::Fixup);
        plan.set_message(0, "First, better\n\nWith a body; and 'quotes'.");
        plan.set_step(1, Step::Pick);
        // one, four, two (squash), three (fixup) → "First, better", "four" with two and three in it.
        assert_eq!(plan.run(&repo).unwrap(), Rebased::Done);
        assert_eq!(subjects(&repo), "base First, better four");
        assert_eq!(git(&repo, &["log", "-1", "--skip=1", "--format=%B"]).trim(), "First, better\n\nWith a body; and 'quotes'.");
        assert_eq!(git(&repo, &["show", "--name-only", "--format=", "HEAD"]).trim(), "four.txt\nthree.txt\ntwo.txt");
        assert!(git(&repo, &["log", "-1", "--format=%B"]).contains("two"), "the squashed message is joined");
        assert!(!work_folder(&repo).unwrap().exists());
    }

    #[test]
    fn drops_and_stops_on_conflicts() {
        let (_tmp, repo, base) = four();
        let mut plan = Plan::read(&repo, &base).unwrap();
        plan.set_step(1, Step::Drop);
        plan.run(&repo).unwrap();
        assert_eq!(subjects(&repo), "base one three four");

        // Two commits changing the same lines, swapped: a conflict.
        let (_tmp, repo, base) = four();
        for text in ["a", "b"] {
            std::fs::write(repo.join("same.txt"), text).unwrap();
            git(&repo, &["add", "-A"]);
            git(&repo, &["commit", "-q", "-m", text]);
        }
        let mut plan = Plan::read(&repo, &base).unwrap();
        let last = plan.items.len() - 1;
        plan.move_item(last, -1);
        assert_eq!(plan.run(&repo).unwrap(), Rebased::Stopped);
        assert_eq!(conflicts::in_progress(&gix::open(&repo).unwrap()).unwrap().kind, conflicts::OpKind::Rebase);
        git(&repo, &["rebase", "--abort"]);

        // Refused, and nothing in progress: git's reason.
        std::fs::write(repo.join("one.txt"), "changed here").unwrap();
        let mut plan = Plan::read(&repo, &base).unwrap();
        plan.set_step(0, Step::Drop);
        assert!(plan.run(&repo).is_err());
    }
}
