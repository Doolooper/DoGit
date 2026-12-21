//! Patches: commits saved as `.patch` files (`git format-patch`), a patch
//! file applied (`git apply` to the working copy, or `git am` for one that
//! `format-patch` made, which becomes commits), and the changes of a file, or
//! some lines of them, as the text of a patch. No UI code here.

use std::collections::BTreeSet;
use std::path::Path;

use anyhow::{Context, Result, bail};
use gix::bstr::ByteSlice;

use crate::diff::{self, ChangeKind, FileChange, FileDiff, LineKind, Options};
use crate::worktree::{probe_git, run_git};

/// The name `git format-patch` gives the patch of a commit: its number and
/// its subject, with a dash for each run of other characters than letters,
/// digits and dots.
pub fn file_name(number: usize, subject: &str) -> String {
    let mut name = String::new();
    for c in subject.chars() {
        if c.is_ascii_alphanumeric() || c == '.' || c == '_' {
            name.push(c);
        } else if !name.ends_with('-') {
            name.push('-');
        }
    }
    let name = name.trim_matches(|c| c == '-' || c == '.');
    // As git: the subject is cut at 64 characters.
    let name: String = name.chars().take(64).collect();
    let name = name.trim_end_matches(['-', '.']);
    if name.is_empty() { format!("{number:04}.patch") } else { format!("{number:04}-{name}.patch") }
}

/// The patch of one commit, as a mail: author, date, message and diff.
pub fn commit_text(repo: &Path, id: &str) -> Result<String> {
    run_git(repo, &["format-patch", "-1", "--stdout", "--no-signature", id], None)
}

/// Write the patch of one commit to `file`.
pub fn save(repo: &Path, id: &str, file: &Path) -> Result<()> {
    let text = commit_text(repo, id)?;
    std::fs::write(file, text).with_context(|| format!("could not write {}", file.display()))
}

/// Write a patch for this commit and each one after it up to HEAD into
/// `folder`, numbered in order; `root` when it has no parent. Merges are left
/// out, as `git format-patch` does. How many were written.
pub fn save_up_to_head(repo: &Path, id: &str, root: bool, folder: &Path) -> Result<usize> {
    if probe_git(repo, &["merge-base", "--is-ancestor", id, "HEAD"]).is_err() {
        bail!("{} is not in the history of the current commit", &id[..id.len().min(8)]);
    }
    let folder = folder.to_string_lossy();
    let range = format!("{id}^..HEAD");
    let args: &[&str] = if root { &["format-patch", "--no-signature", "--root", "-o", &folder, "HEAD"] } else { &["format-patch", "--no-signature", "-o", &folder, &range] };
    let written = run_git(repo, args, None)?;
    Ok(written.lines().filter(|line| !line.trim().is_empty()).count())
}

/// A patch that `git format-patch` made: mails, each with its commit's
/// author and message. How many commits are in it.
pub fn commits_in(text: &[u8]) -> usize {
    // Each mail starts with "From <commit id> <date>", then its headers.
    let starts = text.lines().filter(|line| line.starts_with(b"From ") && line.get(5..45).is_some_and(|id| id.iter().all(u8::is_ascii_hexdigit))).count();
    let has_subject = text.lines().take_while(|line| !line.is_empty()).any(|line| line.starts_with(b"Subject:"));
    if has_subject { starts } else { 0 }
}

/// Apply the patch in `file` in the repository at `workdir`: a plain diff to
/// the working copy, one made by `git format-patch` as commits (with a
/// three-way merge, which leaves conflicts to resolve when it cannot). What
/// was done.
pub fn apply(workdir: &Path, file: &Path) -> Result<String> {
    let text = std::fs::read(file).with_context(|| format!("could not read {}", file.display()))?;
    let name = file.file_name().map_or_else(|| file.display().to_string(), |name| name.to_string_lossy().into_owned());
    let path = file.to_string_lossy();
    match commits_in(&text) {
        0 => {
            run_git(workdir, &["apply", "--", &path], None)?;
            Ok(format!("Applied {name} to the working copy"))
        }
        n => {
            run_git(workdir, &["am", "--3way", &path], None)?;
            Ok(if n == 1 { format!("Applied {name}: 1 commit") } else { format!("Applied {name}: {n} commits") })
        }
    }
}

/// How a file is changed, for the lines above its patch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape<'a> {
    Modified,
    Added,
    Deleted,
    /// From this path.
    Renamed(&'a str),
}

/// The patch of the picked rows of `diff`, the diff of `old` and `new` (the
/// file's text on each side) for the file at `path`: what applying it to
/// `old` does is take only those changes. Lines that are not picked stay as
/// in `old`. `None` when no change is picked.
pub fn picked(path: &str, shape: Shape, old: &[u8], new: &[u8], diff: &FileDiff, picked: &BTreeSet<usize>) -> Option<String> {
    let (old_lines, new_lines): (Vec<&[u8]>, Vec<&[u8]>) = (old.lines_with_terminator().collect(), new.lines_with_terminator().collect());
    let is_change = |i: usize| matches!(diff.lines[i].kind, LineKind::Added | LineKind::Removed);
    let all = (0..diff.lines.len()).filter(|&i| is_change(i)).all(|i| picked.contains(&i));
    let mut hunks = String::new();
    // How many more lines the new side has than the old one, above here.
    let mut delta: i64 = 0;
    let starts: Vec<usize> = (0..diff.lines.len()).filter(|&i| diff.lines[i].kind == LineKind::Hunk).collect();
    let ends = starts.iter().skip(1).copied().chain([diff.lines.len()]);
    for (start, end) in starts.iter().copied().zip(ends) {
        let rows = start + 1..end;
        if !rows.clone().any(|i| is_change(i) && picked.contains(&i)) {
            continue;
        }
        let mut body = String::new();
        let (mut old_start, mut old_count, mut new_count) = (None, 0i64, 0i64);
        for i in rows {
            let line = &diff.lines[i];
            let old_line = || line.old_no.and_then(|no| old_lines.get(no as usize - 1)).copied().unwrap_or_default();
            let (mark, text) = match line.kind {
                LineKind::Context => (' ', old_line()),
                LineKind::Removed if picked.contains(&i) => ('-', old_line()),
                // Not taken: it stays.
                LineKind::Removed => (' ', old_line()),
                LineKind::Added if picked.contains(&i) => ('+', line.new_no.and_then(|no| new_lines.get(no as usize - 1)).copied().unwrap_or_default()),
                LineKind::Added | LineKind::Hunk => continue,
            };
            if mark != '+' {
                old_start.get_or_insert(line.old_no.unwrap_or(0) as i64);
                old_count += 1;
            }
            if mark != '-' {
                new_count += 1;
            }
            body.push(mark);
            body.push_str(&text.to_str_lossy());
            if !text.ends_with(b"\n") {
                body.push_str("\n\\ No newline at end of file\n");
            }
        }
        // As git writes them: a side with no lines starts at the line before.
        let old_start = old_start.unwrap_or(0);
        let mut new_start = if old_count == 0 { 1 } else { old_start + delta };
        if new_count == 0 {
            new_start -= 1;
        }
        hunks.push_str(&format!("@@ -{old_start},{old_count} +{new_start},{new_count} @@\n{body}"));
        delta += new_count - old_count;
    }
    if hunks.is_empty() {
        return None;
    }
    let head = match shape {
        Shape::Added => format!("diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n"),
        Shape::Deleted if all => format!("diff --git a/{path} b/{path}\ndeleted file mode 100644\n--- a/{path}\n+++ /dev/null\n"),
        Shape::Renamed(from) => format!("diff --git a/{from} b/{path}\nrename from {from}\nrename to {path}\n--- a/{from}\n+++ b/{path}\n"),
        Shape::Modified | Shape::Deleted => format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n"),
    };
    Some(head + &hunks)
}

/// The patch of every change in `diff`.
pub fn whole(path: &str, shape: Shape, old: &[u8], new: &[u8], diff: &FileDiff) -> Option<String> {
    picked(path, shape, old, new, diff, &(0..diff.lines.len()).collect())
}

/// The patch of a file changed by a commit, from its text on each side.
/// `None` when it has no lines to show: binary, or the same text.
pub fn of_change(change: &FileChange, old: &[u8], new: &[u8]) -> Option<String> {
    let shape = match (change.kind, &change.old_path) {
        (ChangeKind::Added | ChangeKind::Copied, _) => Shape::Added,
        (ChangeKind::Deleted, _) => Shape::Deleted,
        (ChangeKind::Renamed, Some(from)) => Shape::Renamed(from),
        _ => Shape::Modified,
    };
    let diff = diff::diff_bytes_with(old, new, Options::default());
    whole(&change.path, shape, old, new, &diff)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::{self, Options};
    use crate::worktree::tests_support::{git, temp_dir, temp_repo};

    #[test]
    fn names_patches_as_git_does() {
        assert_eq!(file_name(1, "Fix the parser: don't crash"), "0001-Fix-the-parser-don-t-crash.patch");
        assert_eq!(file_name(12, "  v1.2 release!  "), "0012-v1.2-release.patch");
        assert_eq!(file_name(3, "???"), "0003.patch");
        assert_eq!(file_name(1, &"a".repeat(80)).len(), "0001-".len() + 64 + ".patch".len());
    }

    /// Applies `patch` to `old` with `git apply` and gives the file after it.
    fn applied(old: &str, patch: &str) -> String {
        let (_dir, path) = temp_repo();
        std::fs::write(path.join("a.txt"), old).unwrap();
        std::fs::write(path.join("p.diff"), patch).unwrap();
        git(&path, &["apply", "--", "p.diff"]);
        std::fs::read_to_string(path.join("a.txt")).unwrap()
    }

    #[test]
    fn picked_lines_make_a_patch_that_applies() {
        let old = "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\neleven\ntwelve\n";
        let new = "one\nTWO\nthree\nfour\nfive\nsix\nseven\neight\nnine\nten\nELEVEN\ntwelve\nthirteen\n";
        let diff = diff::diff_file("a.txt", old.as_bytes(), new.as_bytes(), Options::default());
        let rows = |kind: LineKind, text: &str| (0..diff.lines.len()).filter(|&i| diff.lines[i].kind == kind && diff.lines[i].text == text).collect::<Vec<_>>();
        // The whole diff gives the new file.
        let all = whole("a.txt", Shape::Modified, old.as_bytes(), new.as_bytes(), &diff).unwrap();
        assert_eq!(applied(old, &all), new);
        // Only the second hunk's new lines: "eleven" stays, and the first hunk is left out.
        let pick: BTreeSet<usize> = [rows(LineKind::Added, "ELEVEN"), rows(LineKind::Added, "thirteen")].concat().into_iter().collect();
        let patch = picked("a.txt", Shape::Modified, old.as_bytes(), new.as_bytes(), &diff, &pick).unwrap();
        assert_eq!(patch.matches("@@").count(), 2);
        assert_eq!(applied(old, &patch), old.replace("eleven\n", "eleven\nELEVEN\n") + "thirteen\n");
        // Only a line that goes.
        let pick: BTreeSet<usize> = rows(LineKind::Removed, "two").into_iter().collect();
        let patch = picked("a.txt", Shape::Modified, old.as_bytes(), new.as_bytes(), &diff, &pick).unwrap();
        assert_eq!(applied(old, &patch), old.replace("two\n", ""));
        assert!(picked("a.txt", Shape::Modified, old.as_bytes(), new.as_bytes(), &diff, &BTreeSet::new()).is_none());
    }

    #[test]
    fn keeps_a_missing_last_line_break_and_new_files() {
        let (old, new) = ("a\nb", "a\nc");
        let diff = diff::diff_file("a.txt", old.as_bytes(), new.as_bytes(), Options::default());
        let patch = whole("a.txt", Shape::Modified, old.as_bytes(), new.as_bytes(), &diff).unwrap();
        assert!(patch.contains("\\ No newline at end of file"));
        assert_eq!(applied(old, &patch), new);

        let (_dir, path) = temp_repo();
        let diff = diff::diff_file("n.txt", b"", b"x\ny\n", Options::default());
        let patch = whole("n.txt", Shape::Added, b"", b"x\ny\n", &diff).unwrap();
        std::fs::write(path.join("p.diff"), &patch).unwrap();
        git(&path, &["apply", "--", "p.diff"]);
        assert_eq!(std::fs::read_to_string(path.join("n.txt")).unwrap(), "x\ny\n");
    }

    #[test]
    fn saves_commits_and_applies_them_back() {
        let (_dir, repo) = temp_repo();
        let path = repo.as_path();
        std::fs::write(path.join("a.txt"), "1\n").unwrap();
        git(path, &["add", "a.txt"]);
        git(path, &["commit", "-m", "First"]);
        let first = git(path, &["rev-parse", "HEAD"]).trim().to_string();
        for (n, text) in [(2, "1\n2\n"), (3, "1\n2\n3\n")] {
            std::fs::write(path.join("a.txt"), text).unwrap();
            git(path, &["commit", "-am", &format!("Add {n}")]);
        }
        let second = git(path, &["rev-parse", "HEAD~1"]).trim().to_string();

        let out = temp_dir();
        let out = out.0.as_path();
        assert_eq!(save_up_to_head(path, &second, false, out).unwrap(), 2);
        assert_eq!(save_up_to_head(path, &first, true, out.join("all").as_path()).unwrap(), 3);
        let one = out.join("one.patch");
        save(path, &second, &one).unwrap();
        assert_eq!(commits_in(&std::fs::read(&one).unwrap()), 1);
        assert!(commit_text(path, &second).unwrap().contains("Subject: [PATCH] Add 2"));

        // Back to the first commit, then the second one again, as a commit.
        git(path, &["reset", "--hard", &first]);
        assert_eq!(apply(path, &one).unwrap(), "Applied one.patch: 1 commit");
        assert_eq!(git(path, &["log", "-1", "--format=%s"]).trim(), "Add 2");
        // A plain diff only changes the file.
        std::fs::write(out.join("d.diff"), git(path, &["diff", "HEAD~1", "HEAD"])).unwrap();
        git(path, &["reset", "--hard", &first]);
        assert_eq!(apply(path, &out.join("d.diff")).unwrap(), "Applied d.diff to the working copy");
        assert_eq!(std::fs::read_to_string(path.join("a.txt")).unwrap(), "1\n2\n");
        assert_eq!(git(path, &["log", "-1", "--format=%s"]).trim(), "First");
        // Not in the history of HEAD now.
        assert!(save_up_to_head(path, &second, false, out).is_err());
    }
}
