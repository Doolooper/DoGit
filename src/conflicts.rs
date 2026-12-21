//! A merge, cherry-pick, revert or rebase that stopped on conflicts: which
//! one is in progress (read with `gix`), what each conflicted file is, and
//! resolving, continuing, skipping or aborting through the `git` CLI. UI-free;
//! `worktree_view.rs` draws it in the Changes mode.

use std::path::Path;

use anyhow::Result;

use crate::worktree::run_git;

/// What git is in the middle of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpKind {
    Merge,
    CherryPick,
    Revert,
    Rebase,
    /// `git am`, applying mailed patches.
    Am,
}

impl OpKind {
    /// "Merging", "Cherry-picking", ...
    pub fn doing(self) -> &'static str {
        match self {
            OpKind::Merge => "Merging",
            OpKind::CherryPick => "Cherry-picking",
            OpKind::Revert => "Reverting",
            OpKind::Rebase => "Rebasing",
            OpKind::Am => "Applying patches",
        }
    }

    /// "the merge", "the cherry-pick", ...
    pub fn noun(self) -> &'static str {
        match self {
            OpKind::Merge => "the merge",
            OpKind::CherryPick => "the cherry-pick",
            OpKind::Revert => "the revert",
            OpKind::Rebase => "the rebase",
            OpKind::Am => "applying the patches",
        }
    }

    /// The git command that finishes it once every conflict is resolved.
    /// `core.editor=true` keeps git's prepared message instead of opening an
    /// editor that DoGit cannot show; like an editor, it drops the commented
    /// "# Conflicts:" lines (`--cleanup=strip` does that for the merge).
    pub fn continue_args(self) -> Vec<&'static str> {
        match self {
            OpKind::Merge => vec!["commit", "--no-edit", "--cleanup=strip"],
            OpKind::CherryPick => vec!["-c", "core.editor=true", "cherry-pick", "--continue"],
            OpKind::Revert => vec!["-c", "core.editor=true", "revert", "--continue"],
            OpKind::Rebase => vec!["-c", "core.editor=true", "rebase", "--continue"],
            OpKind::Am => vec!["am", "--continue"],
        }
    }

    /// The git command that goes back to where it started.
    pub fn abort_args(self) -> Vec<&'static str> {
        match self {
            OpKind::Merge => vec!["merge", "--abort"],
            OpKind::CherryPick => vec!["cherry-pick", "--abort"],
            OpKind::Revert => vec!["revert", "--abort"],
            OpKind::Rebase => vec!["rebase", "--abort"],
            OpKind::Am => vec!["am", "--abort"],
        }
    }

    /// The git command that leaves out the commit being applied, with the
    /// resolutions made for it, and goes on with the next one. A merge has
    /// one commit to apply: none.
    pub fn skip_args(self) -> Option<Vec<&'static str>> {
        match self {
            OpKind::Merge => None,
            OpKind::CherryPick => Some(vec!["cherry-pick", "--skip"]),
            OpKind::Revert => Some(vec!["revert", "--skip"]),
            OpKind::Rebase => Some(vec!["-c", "core.editor=true", "rebase", "--skip"]),
            OpKind::Am => Some(vec!["am", "--skip"]),
        }
    }

    /// The commit that skipping leaves out: "the commit being cherry-picked", ...
    pub fn skipped(self) -> &'static str {
        match self {
            OpKind::Merge => "the merge",
            OpKind::CherryPick => "the commit being cherry-picked",
            OpKind::Revert => "the commit being reverted",
            OpKind::Rebase => "the commit being replayed",
            OpKind::Am => "the patch being applied",
        }
    }

    /// Continue makes a commit whose message can be changed first: not `git am`,
    /// whose patches bring their own.
    pub fn takes_message(self) -> bool {
        !matches!(self, OpKind::Am)
    }

    /// Whose side "ours" and "theirs" are, for the buttons' hover text.
    /// A rebase replays your commits onto the other branch, so they swap.
    pub fn sides(self) -> (&'static str, &'static str) {
        match self {
            OpKind::Rebase | OpKind::Am => ("the branch being rebased onto", "your commit being replayed"),
            OpKind::Merge => ("your branch", "the branch being merged in"),
            OpKind::CherryPick => ("your branch", "the picked commit"),
            OpKind::Revert => ("your branch", "the undoing of the commit"),
        }
    }
}

/// An operation in progress, with a line about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Operation {
    pub kind: OpKind,
    /// "1a2b3c4d Fix the parser", "feature (2 of 5)", "Merge branch 'x'"; may be empty.
    pub detail: String,
    /// The message git prepared for the commit Continue makes, without its
    /// comment lines ("# Conflicts:"); empty if there is none.
    pub message: String,
}

/// The files git reads the message of the commit Continue makes from, in the
/// git directory: a rebase has its own beside `MERGE_MSG`.
fn message_files(git_dir: &Path, kind: OpKind) -> Vec<std::path::PathBuf> {
    let mut files = Vec::new();
    if kind == OpKind::Rebase && git_dir.join("rebase-merge").is_dir() {
        files.push(git_dir.join("rebase-merge/message"));
    }
    files.push(git_dir.join("MERGE_MSG"));
    files
}

/// `text` without the lines git drops (`comment` and what follows on them),
/// and the blank lines at the end.
pub fn without_comments(text: &str, comment: char) -> String {
    let lines: Vec<&str> = text.lines().filter(|line| !line.starts_with(comment)).collect();
    lines.join("\n").trim_end().to_string()
}

/// The character that starts a comment line in a message: `core.commentChar`, or `#`.
fn comment_char(repo: &gix::Repository) -> char {
    let value = repo.config_snapshot().string("core.commentChar").map(|value| value.to_string());
    match value.as_deref() {
        Some(value) if value != "auto" => value.chars().next().unwrap_or('#'),
        _ => '#',
    }
}

/// The operation in progress in the repository at `repo`, if any. Bisect is
/// not one: it leaves no conflicts to resolve.
pub fn in_progress(repo: &gix::Repository) -> Option<Operation> {
    use gix::state::InProgress;
    let kind = match repo.state()? {
        InProgress::Merge => OpKind::Merge,
        InProgress::CherryPick | InProgress::CherryPickSequence => OpKind::CherryPick,
        InProgress::Revert | InProgress::RevertSequence => OpKind::Revert,
        InProgress::Rebase | InProgress::RebaseInteractive | InProgress::ApplyMailboxRebase => OpKind::Rebase,
        InProgress::ApplyMailbox => OpKind::Am,
        InProgress::Bisect => return None,
    };
    let git_dir = repo.git_dir();
    let read = |name: &str| std::fs::read_to_string(git_dir.join(name)).ok().map(|s| s.trim().to_string());
    let commit_line = |head: &str| -> Option<String> {
        let id = gix::ObjectId::from_hex(read(head)?.as_bytes()).ok()?;
        let commit = repo.find_commit(id).ok()?;
        let summary = commit.message().ok()?.summary().to_string();
        Some(format!("{} {summary}", id.to_hex_with_len(8)))
    };
    let detail = match kind {
        OpKind::Merge => read("MERGE_MSG").and_then(|m| m.lines().next().map(str::to_string)),
        OpKind::CherryPick => commit_line("CHERRY_PICK_HEAD"),
        OpKind::Revert => commit_line("REVERT_HEAD"),
        OpKind::Rebase => {
            let dir = if git_dir.join("rebase-merge").is_dir() { "rebase-merge" } else { "rebase-apply" };
            let branch = read(&format!("{dir}/head-name")).map(|h| h.trim_start_matches("refs/heads/").to_string());
            let step = read(&format!("{dir}/msgnum")).or_else(|| read(&format!("{dir}/next")));
            let end = read(&format!("{dir}/end")).or_else(|| read(&format!("{dir}/last")));
            match (branch, step.zip(end)) {
                (Some(b), Some((n, of))) => Some(format!("{b} ({n} of {of})")),
                (Some(b), None) => Some(b),
                (None, _) => None,
            }
        }
        OpKind::Am => None,
    };
    let message = match kind.takes_message() {
        true => message_files(git_dir, kind).iter().find_map(|file| std::fs::read_to_string(file).ok()),
        false => None,
    };
    let message = message.map_or_else(String::new, |text| without_comments(&text, comment_char(repo)));
    Some(Operation { kind, detail: detail.unwrap_or_default(), message })
}

/// How a file conflicts: the two letters of `git status` for an unmerged path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictKind {
    BothModified,
    BothAdded,
    BothDeleted,
    AddedByUs,
    AddedByThem,
    DeletedByUs,
    DeletedByThem,
}

impl ConflictKind {
    pub fn from_xy(xy: &str) -> ConflictKind {
        match xy {
            "AA" => ConflictKind::BothAdded,
            "DD" => ConflictKind::BothDeleted,
            "AU" => ConflictKind::AddedByUs,
            "UA" => ConflictKind::AddedByThem,
            "DU" => ConflictKind::DeletedByUs,
            "UD" => ConflictKind::DeletedByThem,
            _ => ConflictKind::BothModified, // "UU"
        }
    }

    pub fn describe(self) -> &'static str {
        match self {
            ConflictKind::BothModified => "both changed",
            ConflictKind::BothAdded => "both added",
            ConflictKind::BothDeleted => "both deleted",
            ConflictKind::AddedByUs => "added by ours",
            ConflictKind::AddedByThem => "added by theirs",
            ConflictKind::DeletedByUs => "deleted by ours",
            ConflictKind::DeletedByThem => "deleted by theirs",
        }
    }

        /// Whether the file is still there on that side (`theirs` false: ours).
    fn exists_on(self, theirs: bool) -> bool {
        match self {
            ConflictKind::BothModified | ConflictKind::BothAdded => true,
            ConflictKind::BothDeleted => false,
            ConflictKind::AddedByUs | ConflictKind::DeletedByThem => !theirs,
            ConflictKind::AddedByThem | ConflictKind::DeletedByUs => theirs,
        }
    }

    /// The file has conflict markers to edit (both sides have it).
    pub fn has_markers(self) -> bool {
        matches!(self, ConflictKind::BothModified | ConflictKind::BothAdded)
    }
}

/// Whether a file still has a conflict marker line (`<<<<<<< ...`).
pub fn has_markers(text: &[u8]) -> bool {
    text.split(|&b| b == b'\n').any(|line| line.starts_with(b"<<<<<<< ") || line == b"<<<<<<<")
}

/// The git commands that resolve `path` by taking one side whole.
pub fn take_side_commands(path: &str, kind: ConflictKind, theirs: bool) -> Vec<Vec<String>> {
    let path = path.to_string();
    if kind.exists_on(theirs) {
        let side = if theirs { "--theirs" } else { "--ours" };
        vec![
            vec!["checkout".into(), side.into(), "--".into(), path.clone()],
            vec!["add".into(), "--".into(), path],
        ]
    } else {
        vec![vec!["rm".into(), "-q".into(), "--".into(), path]]
    }
}

/// Resolve `path` with one side's version (`theirs` false: ours).
pub fn take_side(repo: &Path, path: &str, kind: ConflictKind, theirs: bool) -> Result<()> {
    for args in take_side_commands(path, kind, theirs) {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        run_git(repo, &args, None)?;
    }
    Ok(())
}

/// Mark `path` resolved as it is in the working copy (staged, or removed when deleted).
pub fn mark_resolved(repo: &Path, path: &str) -> Result<()> {
    run_git(repo, &["add", "-A", "--", path], None).map(drop)
}

/// Finish the operation; git refuses while files are still in conflict.
/// With a `message`, the commit it makes has that one in place of git's.
pub fn continue_op(repo: &Path, kind: OpKind, message: Option<&str>) -> Result<()> {
    if let Some(message) = message.filter(|_| kind.takes_message()) {
        let git_dir = gix::open(repo)?.git_dir().to_path_buf();
        for file in message_files(&git_dir, kind) {
            std::fs::write(file, format!("{}\n", message.trim_end()))?;
        }
    }
    run_git(repo, &kind.continue_args(), None).map(drop)
}

/// Leave out the commit being applied and go on with the next; git stops
/// again (an error) if that one has conflicts too.
pub fn skip(repo: &Path, kind: OpKind) -> Result<()> {
    match kind.skip_args() {
        Some(args) => run_git(repo, &args, None).map(drop),
        None => anyhow::bail!("A merge cannot be skipped"),
    }
}

/// Go back to before the operation, dropping its changes and any resolutions.
pub fn abort(repo: &Path, kind: OpKind) -> Result<()> {
    run_git(repo, &kind.abort_args(), None).map(drop)
}

/// The merge tool from the user's git config (`merge.tool`), if one is set.
/// DoGit only offers `git mergetool` then: without one git would start a
/// terminal tool that has no terminal here.
pub fn merge_tool(repo: &gix::Repository) -> Option<String> {
    let config = repo.config_snapshot();
    let tool = config.string("merge.guitool").or_else(|| config.string("merge.tool"))?;
    let tool = tool.to_string();
    (!tool.is_empty()).then_some(tool)
}

/// Run the merge tool `tool` on `path` and wait for it to close. It is
/// named: `git mergetool` alone does not read `merge.guitool`.
pub fn run_merge_tool(repo: &Path, tool: &str, path: &str) -> Result<()> {
    run_git(repo, &["mergetool", "--no-prompt", &format!("--tool={tool}"), "--", path], None).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::tests_support::{git, temp_repo};
    use crate::worktree::{self, StatusEntry};

    fn commit(dir: &Path, file: &str, text: &str, message: &str) {
        std::fs::write(dir.join(file), text).unwrap();
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-q", "-m", message]);
    }

    /// main and `other` both change a.txt; `other` also deletes b.txt, which main changes.
    fn conflicting_branches(dir: &Path) {
        commit(dir, "a.txt", "base\n", "base");
        commit(dir, "b.txt", "b\n", "add b");
        git(dir, &["switch", "-q", "-c", "other"]);
        std::fs::remove_file(dir.join("b.txt")).unwrap();
        commit(dir, "a.txt", "theirs\n", "other side");
        git(dir, &["switch", "-q", "main"]);
        std::fs::write(dir.join("b.txt"), "b changed\n").unwrap();
        commit(dir, "a.txt", "ours\n", "our side");
    }

    fn in_progress(dir: &Path) -> Option<Operation> {
        super::in_progress(&gix::open(dir).unwrap())
    }

    fn conflicts(dir: &Path) -> Vec<(String, ConflictKind)> {
        let status = worktree::status(dir).unwrap();
        status.conflicted().map(|e: &StatusEntry| (e.path.clone(), e.conflict.unwrap())).collect()
    }

    #[test]
    fn markers() {
        assert!(has_markers(b"a\n<<<<<<< HEAD\nx\n=======\ny\n>>>>>>> other\n"));
        assert!(!has_markers(b"a\n<<<<<<<< not one\nb\n"));
        assert!(!has_markers(b"plain\n"));
    }

    #[test]
    fn kinds_and_commands() {
        assert_eq!(ConflictKind::from_xy("UU"), ConflictKind::BothModified);
        assert_eq!(ConflictKind::from_xy("UD"), ConflictKind::DeletedByThem);
        assert_eq!(take_side_commands("a", ConflictKind::BothModified, true)[0].join(" "), "checkout --theirs -- a");
        assert_eq!(take_side_commands("a", ConflictKind::DeletedByThem, true)[0].join(" "), "rm -q -- a");
        assert_eq!(take_side_commands("a", ConflictKind::DeletedByThem, false).len(), 2);
        assert_eq!(take_side_commands("a", ConflictKind::BothDeleted, false)[0].join(" "), "rm -q -- a");
        assert_eq!(OpKind::Merge.continue_args().join(" "), "commit --no-edit --cleanup=strip");
        assert_eq!(OpKind::Rebase.abort_args().join(" "), "rebase --abort");
        assert_eq!(OpKind::CherryPick.skip_args().map(|args| args.join(" ")).as_deref(), Some("cherry-pick --skip"));
        assert_eq!(OpKind::Merge.skip_args(), None);
    }

    #[test]
    fn merge_resolve_and_continue() {
        let (_tmp, dir) = temp_repo();
        let dir = dir.as_path();
        assert_eq!(in_progress(dir), None);
        conflicting_branches(dir);
        assert!(run_git(dir, &["merge", "other"], None).is_err());

        let op = in_progress(dir).unwrap();
        assert_eq!((op.kind, op.detail.as_str()), (OpKind::Merge, "Merge branch 'other'"));
        assert_eq!(
            conflicts(dir),
            vec![("a.txt".into(), ConflictKind::BothModified), ("b.txt".into(), ConflictKind::DeletedByThem)]
        );
        assert!(continue_op(dir, OpKind::Merge, None).is_err(), "conflicts left");

        take_side(dir, "a.txt", ConflictKind::BothModified, true).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "theirs\n");
        take_side(dir, "b.txt", ConflictKind::DeletedByThem, false).unwrap();
        assert!(conflicts(dir).is_empty());
        continue_op(dir, OpKind::Merge, None).unwrap();
        assert_eq!(in_progress(dir), None);
        assert_eq!(git(dir, &["log", "-1", "--format=%B"]).trim(), "Merge branch 'other'", "no # Conflicts lines");
        assert_eq!(std::fs::read_to_string(dir.join("b.txt")).unwrap(), "b changed\n");
    }

    #[test]
    fn cherry_pick_edit_and_continue() {
        let (_tmp, dir) = temp_repo();
        let dir = dir.as_path();
        conflicting_branches(dir);
        let theirs = git(dir, &["rev-parse", "other"]).trim().to_string();
        assert!(run_git(dir, &["cherry-pick", &theirs], None).is_err());

        let op = in_progress(dir).unwrap();
        assert_eq!(op.kind, OpKind::CherryPick);
        assert_eq!(op.detail, format!("{} other side", &theirs[..8]));
        // Edited by hand, then marked resolved; b.txt taken from ours.
        std::fs::write(dir.join("a.txt"), "both\n").unwrap();
        mark_resolved(dir, "a.txt").unwrap();
        take_side(dir, "b.txt", ConflictKind::DeletedByThem, false).unwrap();
        continue_op(dir, OpKind::CherryPick, None).unwrap();
        assert_eq!(in_progress(dir), None);
        assert_eq!(git(dir, &["log", "-1", "--format=%B"]).trim(), "other side", "no # Conflicts lines");
        assert_eq!(git(dir, &["show", "HEAD:a.txt"]).trim(), "both");
    }

    #[test]
    fn continue_with_a_changed_message() {
        assert_eq!(without_comments("Fix it\n\n# Conflicts:\n#\ta.txt\n\n", '#'), "Fix it");
        assert_eq!(without_comments("Fix it\n; note\n# kept\n", ';'), "Fix it\n# kept");
        // Theirs where it has the file, so that something changes; a rebase swaps the sides.
        let resolve = |dir: &Path| {
            for (path, kind) in conflicts(dir) {
                take_side(dir, &path, kind, kind.exists_on(true)).unwrap();
            }
        };
        for (start, kind, prepared) in [
            (vec!["merge", "other"], OpKind::Merge, "Merge branch 'other'"),
            (vec!["cherry-pick", "other"], OpKind::CherryPick, "other side"),
            (vec!["rebase", "other"], OpKind::Rebase, "our side"),
        ] {
            let (_tmp, dir) = temp_repo();
            let dir = dir.as_path();
            conflicting_branches(dir);
            assert!(run_git(dir, &start, None).is_err());
            let op = in_progress(dir).unwrap();
            assert_eq!((op.kind, op.message.as_str()), (kind, prepared), "{kind:?}");
            resolve(dir);
            continue_op(dir, kind, Some("Changed\n\nWith a body")).unwrap();
            assert_eq!(in_progress(dir), None, "{kind:?}");
            assert_eq!(git(dir, &["log", "-1", "--format=%B"]).trim(), "Changed\n\nWith a body", "{kind:?}");
        }
    }

    #[test]
    fn rebase_and_abort() {
        let (_tmp, dir) = temp_repo();
        let dir = dir.as_path();
        conflicting_branches(dir);
        let before = git(dir, &["rev-parse", "HEAD"]);
        assert!(run_git(dir, &["rebase", "other"], None).is_err());

        let op = in_progress(dir).unwrap();
        assert_eq!((op.kind, op.detail.as_str()), (OpKind::Rebase, "main (1 of 1)"));
        assert!(!conflicts(dir).is_empty());
        abort(dir, OpKind::Rebase).unwrap();
        assert_eq!(in_progress(dir), None);
        assert_eq!(git(dir, &["rev-parse", "HEAD"]), before);
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "ours\n");
    }

    #[test]
    fn skip_leaves_the_commit_out() {
        let (_tmp, dir) = temp_repo();
        let dir = dir.as_path();
        conflicting_branches(dir);
        let ours = git(dir, &["rev-parse", "HEAD"]);
        // A cherry-pick of two commits: the first conflicts and is skipped, the second applies.
        git(dir, &["switch", "-q", "other"]);
        commit(dir, "c.txt", "c\n", "add c");
        git(dir, &["switch", "-q", "main"]);
        assert!(run_git(dir, &["cherry-pick", "other~1", "other"], None).is_err());
        assert_eq!(in_progress(dir).map(|op| op.kind), Some(OpKind::CherryPick));
        skip(dir, OpKind::CherryPick).unwrap();
        assert_eq!(in_progress(dir), None);
        assert_eq!(git(dir, &["log", "-1", "--format=%s"]).trim(), "add c");
        assert_eq!(git(dir, &["rev-parse", "HEAD~1"]), ours, "other side left out");
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "ours\n");

        // A rebase of one commit that is skipped: the branch ends on the other one.
        git(dir, &["reset", "-q", "--hard", ours.trim()]);
        assert!(run_git(dir, &["rebase", "other~1"], None).is_err());
        skip(dir, OpKind::Rebase).unwrap();
        assert_eq!(in_progress(dir), None);
        assert_eq!(git(dir, &["rev-parse", "HEAD"]), git(dir, &["rev-parse", "other~1"]));
        assert!(skip(dir, OpKind::Merge).is_err());
    }

    #[test]
    fn stash_conflict_has_no_operation() {
        let (_tmp, dir) = temp_repo();
        let dir = dir.as_path();
        commit(dir, "a.txt", "base\n", "base");
        std::fs::write(dir.join("a.txt"), "stashed\n").unwrap();
        git(dir, &["stash", "-q"]);
        commit(dir, "a.txt", "committed\n", "change");
        assert!(run_git(dir, &["stash", "pop"], None).is_err());
        assert_eq!(in_progress(dir), None);
        assert_eq!(conflicts(dir), vec![("a.txt".into(), ConflictKind::BothModified)]);
        mark_resolved(dir, "a.txt").unwrap();
        assert!(conflicts(dir).is_empty());
    }
}
