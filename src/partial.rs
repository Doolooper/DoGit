//! Staging, unstaging and discarding some lines of a file: which lines of its
//! diff are picked, and the file with only those changed. No UI code here.

use std::collections::BTreeSet;
use std::ops::Range;
use std::path::Path;

use anyhow::{Context, Result, bail};
use gix::bstr::ByteSlice;

use crate::diff::{self, ChangeKind, FileDiff, LineKind};
use crate::discard::Discard;
use crate::nav;
use crate::worktree::{self, StatusEntry, run_git};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Stage,
    Unstage,
    Discard,
}

/// Whether lines of the file can be picked. A file that is gone, or that is
/// not plain text to git, is taken whole.
pub fn can_split(entry: &StatusEntry, staged: bool, diff: &FileDiff) -> bool {
    let kind = if staged { entry.staged } else { entry.unstaged };
    !entry.is_conflicted() && !entry.nested && kind != Some(ChangeKind::Deleted) && diff.note.is_none() && !diff.lines.is_empty()
}

fn is_change(diff: &FileDiff, i: usize) -> bool {
    matches!(diff.lines[i].kind, LineKind::Added | LineKind::Removed)
}

/// The rows of each hunk, its header first.
fn hunks(diff: &FileDiff) -> Vec<Range<usize>> {
    let starts: Vec<usize> = (0..diff.lines.len()).filter(|&i| diff.lines[i].kind == LineKind::Hunk).collect();
    let ends = starts.iter().skip(1).copied().chain([diff.lines.len()]);
    starts.iter().copied().zip(ends).map(|(start, end)| start..end).collect()
}

/// The changed lines of the hunk that row `i` is in.
pub fn hunk_lines(diff: &FileDiff, i: usize) -> BTreeSet<usize> {
    hunks(diff).into_iter().find(|hunk| hunk.contains(&i)).into_iter().flatten().filter(|&i| is_change(diff, i)).collect()
}

/// "1 line", "3 lines".
pub fn count(lines: &BTreeSet<usize>) -> String {
    format!("{} line{}", lines.len(), if lines.len() == 1 { "" } else { "s" })
}

/// The rows picked in a diff, by hunk or line by line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick {
    lines: BTreeSet<usize>,
    /// Where it began, and the row the keys are on.
    anchor: usize,
    at: usize,
    by_line: bool,
}

impl Pick {
    /// The whole hunk around row `i`.
    pub fn hunk(diff: &FileDiff, i: usize) -> Option<Self> {
        let start = hunks(diff).into_iter().find(|hunk| hunk.contains(&i))?.start;
        Some(Self { lines: hunk_lines(diff, i), anchor: start, at: start, by_line: false })
    }

    /// What a press on row `i` picks: a changed line, or the hunk of a header.
    pub fn press(diff: &FileDiff, i: usize) -> Option<Self> {
        match diff.lines.get(i)?.kind {
            LineKind::Hunk => Self::hunk(diff, i),
            LineKind::Context => None,
            _ => Some(Self { lines: [i].into(), anchor: i, at: i, by_line: true }),
        }
    }

    /// The first hunk, or the `nth` hunk or line, or the last when there are fewer.
    pub fn nth(diff: &FileDiff, by_line: bool, nth: usize) -> Option<Self> {
        let units = units(diff, by_line);
        Self::press(diff, *units.get(nth).or(units.last())?)
    }

    pub fn lines(&self) -> &BTreeSet<usize> {
        &self.lines
    }

    /// The row to keep in view.
    pub fn at(&self) -> usize {
        self.at
    }

    pub fn by_line(&self) -> bool {
        self.by_line
    }

    /// Which hunk or line of the diff it begins with.
    pub fn ordinal(&self, diff: &FileDiff) -> usize {
        let first = if self.by_line { self.lines.first().copied().unwrap_or(self.at) } else { self.anchor.min(self.at) };
        units(diff, self.by_line).partition_point(|&unit| unit < first)
    }

    /// Everything from where it began to row `i`.
    pub fn extend(&mut self, diff: &FileDiff, i: usize) {
        self.at = i;
        let (from, to) = (self.anchor.min(i), self.anchor.max(i));
        let to = if self.by_line { to + 1 } else { hunks(diff).into_iter().find(|hunk| hunk.contains(&to)).map_or(to + 1, |hunk| hunk.end) };
        self.lines = (from..to.min(diff.lines.len())).filter(|&i| is_change(diff, i)).collect();
    }

    /// Add what a press on row `i` picks, or take it out. `None` when nothing is left.
    pub fn toggle(mut self, diff: &FileDiff, i: usize) -> Option<Self> {
        let Some(other) = Self::press(diff, i) else { return Some(self) };
        if other.lines.is_subset(&self.lines) {
            self.lines.retain(|line| !other.lines.contains(line));
        } else {
            self.lines.extend(&other.lines);
        }
        (self.anchor, self.at, self.by_line) = (i, i, true);
        (!self.lines.is_empty()).then_some(self)
    }

    /// `by` hunks or lines further, or up to there as well.
    pub fn step(&mut self, diff: &FileDiff, by: isize, extend: bool) {
        let units = units(diff, self.by_line);
        // The unit it is on, or the one before when it ended between two.
        let here = units.partition_point(|&unit| unit <= self.at).checked_sub(1);
        let Some(&to) = nav::step(here, units.len(), by).and_then(|to| units.get(to)) else { return };
        if extend {
            self.extend(diff, to);
        } else if let Some(there) = Self::press(diff, to) {
            *self = there;
        }
    }

    /// From a hunk to its first line, or from a line to its hunk.
    pub fn narrow(&mut self, diff: &FileDiff, by_line: bool) {
        if self.by_line != by_line {
            let to = if by_line { self.lines.first().and_then(|&i| Self::press(diff, i)) } else { Self::hunk(diff, self.at) };
            if let Some(to) = to {
                *self = to;
            }
        }
    }
}

/// The rows the keys stop at: the changed lines, or the headers of the hunks.
fn units(diff: &FileDiff, by_line: bool) -> Vec<usize> {
    (0..diff.lines.len()).filter(|&i| if by_line { is_change(diff, i) } else { diff.lines[i].kind == LineKind::Hunk }).collect()
}

/// Lines of a file's diff, as it is shown, and what is to be done with them.
#[derive(Clone, Debug)]
pub struct Partial {
    pub entry: StatusEntry,
    pub diff: std::sync::Arc<FileDiff>,
    pub lines: BTreeSet<usize>,
}

impl Partial {
    /// Every change is picked: it is the same as the whole file, which can then
    /// also become deleted or untracked. Not so for a renamed one, as its diff
    /// does not show the rename.
    pub fn is_whole(&self, act: Act) -> bool {
        let renamed = act == Act::Unstage && matches!(self.entry.staged, Some(ChangeKind::Renamed | ChangeKind::Copied));
        // Not when changes of whitespace are hidden: they stay as they are.
        !renamed && !self.diff.hides_space && (0..self.diff.lines.len()).all(|i| !is_change(&self.diff, i) || self.lines.contains(&i))
    }

    pub fn question(&self) -> String {
        format!("Discard {} of the changes to {}? This cannot be undone.", count(&self.lines), self.entry.path)
    }

    pub fn run(&self, repo: &gix::Repository, act: Act) -> Result<()> {
        let workdir = repo.workdir().context("bare repository has no working copy")?;
        let path = &self.entry.path;
        let sides = worktree::sides(repo, &self.entry, act == Act::Unstage)?;
        if diff::diff_file(path, &sides.old, &sides.new, self.diff.options).lines != self.diff.lines {
            bail!("{path} has changed since this was shown; nothing was done");
        }
        if self.is_whole(act) {
            return match act {
                Act::Stage => worktree::stage(workdir, std::slice::from_ref(path)),
                Act::Unstage => worktree::unstage(workdir, std::slice::from_ref(path)),
                Act::Discard => Discard::new([self.entry.clone()]).map_or(Ok(()), |discard| discard.run(workdir)),
            };
        }
        if act != Act::Unstage {
            check_stored_as_shown(workdir, path, &sides.new)?;
        }
        let blend = |base: &[u8], other: &[u8]| blend(&self.diff, &self.lines, base, other, act == Act::Stage);
        match act {
            Act::Stage => write_index(workdir, &self.entry, &blend(&sides.old, &sides.new)),
            Act::Unstage => write_index(workdir, &self.entry, &blend(&sides.new, &sides.old)),
            Act::Discard => {
                // Into the file as it is: lines that come back get its line endings.
                let text = match &sides.raw {
                    Some(raw) => blend(raw, &sides.old.replace("\n", "\r\n")),
                    None => blend(&sides.new, &sides.old),
                };
                std::fs::write(workdir.join(path), text).with_context(|| format!("could not write {path}"))
            }
        }
    }
}

/// Only a file that git stores as it is shown can be put together from lines.
/// Not so with a filter (LFS), an encoding or line endings that git changes.
fn check_stored_as_shown(workdir: &Path, path: &str, shown: &[u8]) -> Result<()> {
    if workdir.join(path).symlink_metadata()?.is_symlink() {
        bail!("{path} is a symbolic link: take the whole file");
    }
    let stored = run_git(workdir, &["hash-object", "--", path], None)?;
    if stored != run_git(workdir, &["hash-object", "--stdin"], Some(shown))? {
        bail!("Git converts {path} when it is staged (a filter, or line endings): take the whole file");
    }
    Ok(())
}

/// Make `text` the staged version of the file.
fn write_index(workdir: &Path, entry: &StatusEntry, text: &[u8]) -> Result<()> {
    let path = &entry.path;
    let spec = format!(":(literal){path}");
    if entry.untracked {
        // By name only, for git to say if it can be executed.
        run_git(workdir, &["add", "-N", "--", &spec], None)?;
    }
    let staged = run_git(workdir, &["ls-files", "-s", "-z", "--", &spec], None)?;
    let mode = match staged.split_once(' ') {
        Some((mode @ ("100644" | "100755"), _)) if staged.matches('\0').count() == 1 => mode,
        _ => bail!("{path} is not a plain file in the index: take the whole file"),
    };
    let id = run_git(workdir, &["hash-object", "-w", "--stdin"], Some(text))?;
    run_git(workdir, &["update-index", "-z", "--index-info"], Some(format!("{mode} {}\t{path}\0", id.trim()).as_bytes())).map(drop)
}

/// `base`, one side of `diff`, with the picked lines as in `other`, the other
/// side; `to_new` when that is the new one.
fn blend(diff: &FileDiff, picked: &BTreeSet<usize>, base: &[u8], other: &[u8], to_new: bool) -> Vec<u8> {
    let (base, other): (Vec<&[u8]>, Vec<&[u8]>) = (base.lines_with_terminator().collect(), other.lines_with_terminator().collect());
    let (leaves, comes) = if to_new { (LineKind::Removed, LineKind::Added) } else { (LineKind::Added, LineKind::Removed) };
    let number = |i: usize, old: bool| if old { diff.lines[i].old_no } else { diff.lines[i].new_no }.map_or(0, |no| no as usize);

    let mut out: Vec<&[u8]> = Vec::new();
    // Lines of `base` that are done. A hunk that does not begin with unchanged
    // lines is at the start of the file.
    let mut done = 0;
    let mut i = 0;
    while i < diff.lines.len() {
        if !is_change(diff, i) {
            if diff.lines[i].kind == LineKind::Context {
                let to = number(i, to_new);
                out.extend(&base[done..to]);
                done = to;
            }
            i += 1;
            continue;
        }
        let end = (i..diff.lines.len()).find(|&i| !is_change(diff, i)).unwrap_or(diff.lines.len());
        let here: Vec<usize> = (i..end).filter(|&i| diff.lines[i].kind == leaves).collect();
        let mut coming = (i..end).filter(|i| diff.lines[*i].kind == comes && picked.contains(i)).map(|i| other[number(i, !to_new) - 1]);
        let last = here.iter().rev().find(|i| picked.contains(i));
        if last.is_none() && !to_new {
            out.extend(coming.by_ref());
        }
        for i in &here {
            if picked.contains(i) {
                // A line in the place of each one that goes, then the rest of them.
                out.extend(coming.next());
                if Some(i) == last {
                    out.extend(coming.by_ref());
                }
            } else {
                out.push(base[number(*i, to_new) - 1]);
            }
        }
        out.extend(coming);
        done += here.len();
        i = end;
    }
    out.extend(&base[done..]);

    let ending: &[u8] = if out.iter().any(|line| line.ends_with(b"\r\n")) { b"\r\n" } else { b"\n" };
    let mut text = Vec::new();
    for (i, line) in out.iter().enumerate() {
        text.extend_from_slice(line);
        // The last line of a file that does not end with a line break can be further up now.
        if i + 1 < out.len() && !line.ends_with(b"\n") {
            text.extend_from_slice(ending);
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::tests_support::{TempDir, git, temp_repo};
    use std::path::PathBuf;
    use std::sync::Arc;

    /// The rows that read like these, "+b" or "-b".
    fn rows(diff: &FileDiff, wanted: &str) -> BTreeSet<usize> {
        let find = |text: &str| {
            let kind = if text.starts_with('+') { LineKind::Added } else { LineKind::Removed };
            diff.lines.iter().position(|line| line.kind == kind && line.text == text[1..]).unwrap_or_else(|| panic!("no {text}"))
        };
        wanted.split_whitespace().map(find).collect()
    }

    fn spaced(text: &str) -> String {
        text.split(' ').map(|word| format!("{word}\n")).collect()
    }

    /// `old` and `new` are words, one to a line. What staging and reverting the picked ones make.
    fn blended(old: &str, new: &str, picked: &str) -> [String; 2] {
        let (old, new) = (spaced(old), spaced(new));
        let diff = diff::diff_bytes(old.as_bytes(), new.as_bytes());
        let picked = rows(&diff, picked);
        [(&old, &new, true), (&new, &old, false)].map(|(base, other, to_new)| {
            let text = blend(&diff, &picked, base.as_bytes(), other.as_bytes(), to_new);
            String::from_utf8(text).unwrap().trim_end().replace('\n', " ")
        })
    }

    #[test]
    fn puts_picked_lines_where_they_belong() {
        let of = |old, new, picked, staged: &str, reverted: &str| assert_eq!(blended(old, new, picked), [staged, reverted], "{old} > {new}: {picked}");
        of("a b c", "a x b c", "+x", "a x b c", "a b c");
        of("a b c", "a c", "-b", "a c", "a b c");
        // Of several changed lines each one stays in its place.
        of("k a b c z", "k A B C z", "-a +A", "k A b c z", "k a B C z");
        of("k a b c z", "k A B C z", "-b +B", "k a B c z", "k A b C z");
        of("k a b c z", "k A B C z", "-a +A -c +C", "k A b C z", "k a B c z");
        of("k a b c z", "k N z", "-c +N", "k a b N z", "k c z");
        // Only one half of a change: both are there.
        of("k a b z", "k A B z", "+A", "k a b A z", "k B z");
        of("k a b z", "k A B z", "-a", "k b z", "k a A B z");
        // The start and the end of the file, and lines in between that are not shown.
        of("a 1 2 3 4 5 6 7 8 9 z", "b 1 2 3 4 5 6 7 8 9 y", "-z +y", "a 1 2 3 4 5 6 7 8 9 y", "b 1 2 3 4 5 6 7 8 9 z");
        of("a 1 2 3 4 5 6 7 8 9 z", "n a 1 2 3 4 5 6 7 8 9", "+n", "n a 1 2 3 4 5 6 7 8 9 z", "a 1 2 3 4 5 6 7 8 9");
    }

    /// With all lines picked it is the other side, with none nothing changes.
    #[test]
    fn all_lines_make_the_other_side() {
        let mut seed = 7u32;
        let mut random = |below: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) % below
        };
        for _ in 0..500 {
            let mut text = || {
                let words: Vec<String> = (0..random(30)).map(|_| random(6).to_string()).collect();
                words.join("\n") + if random(2) == 0 { "\n" } else { "" }
            };
            let (old, new) = (text(), text());
            let diff = diff::diff_bytes(old.as_bytes(), new.as_bytes());
            if diff.note.is_some() {
                continue;
            }
            let all: BTreeSet<usize> = (0..diff.lines.len()).filter(|&i| is_change(&diff, i)).collect();
            for (base, other, to_new) in [(&old, &new, true), (&new, &old, false)] {
                let made = |picked| String::from_utf8(blend(&diff, picked, base.as_bytes(), other.as_bytes(), to_new)).unwrap();
                assert_eq!(&made(&all), other, "{diff:?}");
                assert_eq!(&made(&BTreeSet::new()), base, "{diff:?}");
            }
        }
    }

    #[test]
    fn a_last_line_without_a_break_gets_one_when_more_follows() {
        let diff = diff::diff_bytes(b"a\nb", b"a\nb\nc");
        // Shown as -b +b +c.
        assert_eq!(blend(&diff, &rows(&diff, "+c"), b"a\nb", b"a\nb\nc", true), b"a\nb\nc");
        assert_eq!(blend(&diff, &rows(&diff, "-b"), b"a\r\nb\r\nc", b"a\r\nb", false), b"a\r\nb\r\nb\r\nc");
    }

    #[test]
    fn picks_hunks_and_lines() {
        let diff = diff::diff_bytes(spaced("a b 1 2 3 4 5 6 7 8 c").as_bytes(), spaced("A B 1 2 3 4 5 6 7 8 C D").as_bytes());
        // Header, -a -b +A +B, three lines; header, three lines, -c +C +D.
        let picked = |pick: &Pick| pick.lines.iter().copied().collect::<Vec<_>>();
        let mut pick = Pick::nth(&diff, false, 0).unwrap();
        assert_eq!((picked(&pick), pick.at()), (vec![1, 2, 3, 4], 0));
        pick.step(&diff, 1, false);
        assert_eq!((picked(&pick), pick.at(), pick.ordinal(&diff)), (vec![12, 13, 14], 8, 1));
        pick.step(&diff, 5, false);
        assert_eq!(pick.at(), 8);
        pick.step(&diff, -1, true);
        assert_eq!((picked(&pick), pick.ordinal(&diff)), (vec![1, 2, 3, 4, 12, 13, 14], 0));

        // Right goes to the first line, left back to the hunk.
        pick = Pick::hunk(&diff, 10).unwrap();
        pick.narrow(&diff, true);
        assert_eq!((picked(&pick), pick.ordinal(&diff)), (vec![12], 4));
        pick.step(&diff, 1, true);
        assert_eq!((picked(&pick), pick.ordinal(&diff)), (vec![12, 13], 4));
        // On into the other hunk, past what is not changed.
        pick.step(&diff, -3, false);
        assert_eq!(picked(&pick), [3]);
        pick.narrow(&diff, false);
        assert_eq!(picked(&pick), [1, 2, 3, 4]);

        // The mouse: a line, up to another, some on their own.
        assert_eq!(Pick::press(&diff, 6), None);
        pick = Pick::press(&diff, 2).unwrap();
        pick.extend(&diff, 10);
        assert_eq!(picked(&pick), [2, 3, 4]);
        pick.extend(&diff, 1);
        assert_eq!(picked(&pick), [1, 2]);
        pick = pick.toggle(&diff, 13).unwrap().toggle(&diff, 1).unwrap().toggle(&diff, 6).unwrap();
        assert_eq!(picked(&pick), [2, 13]);
        assert_eq!(pick.toggle(&diff, 13).unwrap().toggle(&diff, 2), None);
        assert_eq!((Pick::nth(&diff, true, 99).unwrap().at(), count(&[1].into()).as_str()), (14, "1 line"));
    }

    struct Files(#[allow(dead_code)] TempDir, PathBuf);

    impl Files {
        fn new(text: &str) -> Self {
            let (tmp, repo) = temp_repo();
            let files = Self(tmp, repo);
            files.write("a.txt", text);
            git(&files.1, &["add", "."]);
            git(&files.1, &["commit", "-q", "-m", "first"]);
            files
        }

        fn write(&self, file: &str, text: &str) {
            std::fs::write(self.1.join(file), text).unwrap();
        }

        fn read(&self, file: &str) -> String {
            std::fs::read_to_string(self.1.join(file)).unwrap()
        }

        fn staged(&self, file: &str) -> String {
            git(&self.1, &["show", &format!(":{file}")])
        }

        fn partial(&self, file: &str, staged: bool, lines: &str) -> (gix::Repository, Partial) {
            self.partial_with(file, staged, lines, diff::Options::default())
        }

        fn partial_with(&self, file: &str, staged: bool, lines: &str, options: diff::Options) -> (gix::Repository, Partial) {
            let repo = gix::open(&self.1).unwrap();
            let status = worktree::status(&self.1).unwrap();
            let entry = status.entries.iter().find(|e| e.path == file).unwrap().clone();
            let diff = worktree::entry_diff(&repo, &entry, staged, options).unwrap();
            assert!(can_split(&entry, staged, &diff));
            let lines = rows(&diff, lines);
            (repo, Partial { entry, diff: Arc::new(diff), lines })
        }

        fn run(&self, file: &str, act: Act, lines: &str) -> Result<()> {
            let (repo, partial) = self.partial(file, act == Act::Unstage, lines);
            partial.run(&repo, act)
        }
    }

    #[test]
    fn stages_unstages_and_discards_lines() {
        let files = Files::new("a\nb\nc\n");
        files.write("a.txt", "A\nb\nC\nd\n");
        files.run("a.txt", Act::Stage, "-a +A +d").unwrap();
        assert_eq!((files.staged("a.txt").as_str(), files.read("a.txt").as_str()), ("A\nb\nc\nd\n", "A\nb\nC\nd\n"));
        files.run("a.txt", Act::Unstage, "+d").unwrap();
        assert_eq!(files.staged("a.txt"), "A\nb\nc\n");
        files.run("a.txt", Act::Discard, "-c +C").unwrap();
        assert_eq!((files.staged("a.txt").as_str(), files.read("a.txt").as_str()), ("A\nb\nc\n", "A\nb\nc\nd\n"));
        // The rest at once is the whole file.
        files.run("a.txt", Act::Discard, "+d").unwrap();
        files.run("a.txt", Act::Unstage, "-a +A").unwrap();
        assert_eq!((files.staged("a.txt").as_str(), files.read("a.txt").as_str()), ("a\nb\nc\n", "A\nb\nc\n"));
    }

    #[test]
    fn lines_staged_with_whitespace_ignored_leave_it() {
        let files = Files::new("a\n  b\nc\n");
        files.write("a.txt", "a\n\tb\nC\n");
        // Every line shown is picked, but the change of b's indent is not shown.
        let (repo, partial) = files.partial_with("a.txt", false, "-c +C", diff::Options::IGNORE_SPACE);
        assert!(!partial.is_whole(Act::Stage));
        partial.run(&repo, Act::Stage).unwrap();
        assert_eq!(files.staged("a.txt"), "a\n  b\nC\n");
        // And back, from the staged diff, also with whitespace ignored.
        let (repo, partial) = files.partial_with("a.txt", true, "-c +C", diff::Options::IGNORE_SPACE);
        partial.run(&repo, Act::Unstage).unwrap();
        assert_eq!(files.staged("a.txt"), "a\n  b\nc\n");
    }

    #[test]
    fn a_new_file_can_be_staged_in_parts() {
        let files = Files::new("a\n");
        // A name that is a pattern, and has what separates fields elsewhere.
        for name in ["[n],w.txt", "-n.txt"] {
            files.write(name, "one\ntwo\nthree\n");
            files.run(name, Act::Stage, "+one +three").unwrap();
            assert_eq!(files.staged(name), "one\nthree\n");
            files.run(name, Act::Unstage, "+one").unwrap();
            assert_eq!(files.staged(name), "three\n");
            files.run(name, Act::Discard, "+two").unwrap();
            assert_eq!(files.read(name), "one\nthree\n");
        }
        // Unstaging all of it makes it untracked, and discarding that deletes it.
        files.run("-n.txt", Act::Unstage, "+three").unwrap();
        files.run("-n.txt", Act::Discard, "+one +three").unwrap();
        assert!(!files.1.join("-n.txt").exists());
    }

    #[test]
    fn unstaging_lines_keeps_a_rename() {
        let text: String = (0..20).map(|i| format!("line{i}\n")).collect();
        let files = Files::new(&text);
        git(&files.1, &["mv", "a.txt", "b.txt"]);
        files.write("b.txt", &format!("{text}more\n"));
        git(&files.1, &["add", "."]);
        files.run("b.txt", Act::Unstage, "+more").unwrap();
        assert_eq!(files.staged("b.txt"), text);
        assert_eq!(git(&files.1, &["diff", "--cached", "--name-status"]).split_whitespace().collect::<Vec<_>>(), ["R100", "a.txt", "b.txt"]);
    }

    #[test]
    fn line_endings_stay() {
        let files = Files::new("a\nb\nc\n");
        git(&files.1, &["config", "core.autocrlf", "true"]);
        files.write("a.txt", "A\r\nb\r\nC\r\n");
        files.run("a.txt", Act::Stage, "-a +A").unwrap();
        assert_eq!((files.staged("a.txt").as_str(), files.read("a.txt").as_str()), ("A\nb\nc\n", "A\r\nb\r\nC\r\n"));
        files.write("a.txt", "A\r\nB\r\nC\r\n");
        files.run("a.txt", Act::Discard, "-c +C").unwrap();
        assert_eq!(files.read("a.txt"), "A\r\nB\r\nc\r\n");
        // Git would store these as they are, which is not what is shown.
        git(&files.1, &["config", "core.autocrlf", "false"]);
        files.write("a.txt", "A\r\nB\r\nC\r\n");
        assert!(files.run("a.txt", Act::Stage, "+B").unwrap_err().to_string().contains("take the whole file"));
        assert_eq!(files.staged("a.txt"), "A\nb\nc\n");
    }

    #[test]
    fn a_file_that_git_converts_is_taken_whole() {
        let files = Files::new("a $Id$\nb\n");
        files.write(".gitattributes", "a.txt ident\n");
        files.write("a.txt", "a $Id: 123 $\nB\nC\n");
        let error = files.run("a.txt", Act::Stage, "+C").unwrap_err().to_string();
        assert!(error.contains("take the whole file"), "{error}");
        assert_eq!(files.staged("a.txt"), "a $Id$\nb\n");
    }

    #[test]
    fn nothing_is_done_to_a_file_that_changed_since() {
        let files = Files::new("a\nb\n");
        files.write("a.txt", "A\nb\nc\n");
        for act in [Act::Stage, Act::Discard] {
            files.write("a.txt", "A\nb\nc\n");
            let (repo, partial) = files.partial("a.txt", false, "+c");
            files.write("a.txt", "A\nb\nother\n");
            assert!(partial.run(&repo, act).unwrap_err().to_string().contains("has changed since"));
            assert_eq!((files.staged("a.txt").as_str(), files.read("a.txt").as_str()), ("a\nb\n", "A\nb\nother\n"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn keeps_whether_a_file_can_be_executed() {
        use std::os::unix::fs::PermissionsExt;
        let files = Files::new("a\n");
        files.write("run.sh", "one\ntwo\n");
        std::fs::set_permissions(files.1.join("run.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        files.run("run.sh", Act::Stage, "+one").unwrap();
        assert!(git(&files.1, &["ls-files", "-s", "run.sh"]).starts_with("100755"));
        files.run("run.sh", Act::Discard, "+two").unwrap();
        assert_eq!(files.1.join("run.sh").metadata().unwrap().permissions().mode() & 0o777, 0o755);
    }
}
