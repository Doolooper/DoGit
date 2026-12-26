//! Changed files of a commit and line diffs of single files.
//!
//! Like `git.rs` and `graph.rs`, this module has no UI code: it produces plain
//! data (`FileChange`, `FileDiff`) for the views to draw.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, OnceLock};
use std::sync::atomic::{AtomicUsize, Ordering};

use anyhow::{Context, Result};
use gix::ObjectId;
use gix::bstr::ByteSlice;
use gix::diff::blob::{Algorithm, Diff, InternedInput, sources::byte_lines};
use gix::object::tree::diff::ChangeDetached;

use crate::git;
use crate::highlight::{self, Language, State};
use crate::rows::Rows;
use crate::stop::Stop;
use crate::whitespace;
use crate::words::{self, Places};

/// Lines of unchanged text shown around each change, like `git diff`.
pub const CONTEXT_LINES: u32 = 3;

/// How a diff is made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// Lines that differ only in whitespace are the same, as `git diff -w`.
    pub ignore_space: bool,
    /// Every line of the file, not only those around the changes.
    pub whole: bool,
}

impl Options {
    #[cfg(test)]
    pub const IGNORE_SPACE: Options = Options { ignore_space: true, whole: false };
    #[cfg(test)]
    pub const WHOLE: Options = Options { ignore_space: false, whole: true };
}
/// Files larger than this are not diffed.
pub const MAX_DIFF_BYTES: usize = 20 * 1024 * 1024;
/// Git treats a file as binary when it has a NUL byte in its first 8000 bytes.
const BINARY_PROBE_BYTES: usize = 8000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Deleted,
    Modified,
    Renamed,
    Copied,
}

impl ChangeKind {
    /// One-letter code as in `git status --short`.
    pub fn letter(self) -> &'static str {
        match self {
            ChangeKind::Added => "A",
            ChangeKind::Deleted => "D",
            ChangeKind::Modified => "M",
            ChangeKind::Renamed => "R",
            ChangeKind::Copied => "C",
        }
    }
}

#[derive(Clone, Debug)]
pub struct FileChange {
    pub kind: ChangeKind,
    /// Path after the change (or the deleted path for deletions).
    pub path: String,
    /// Path before a rename or copy.
    pub old_path: Option<String>,
    pub old_id: Option<ObjectId>,
    pub new_id: Option<ObjectId>,
    /// A submodule commit pointer rather than a file.
    pub is_submodule: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    /// `@@ -a,b +c,d @@` header of a hunk.
    Hunk,
    Context,
    Added,
    Removed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    /// 1-based line number in the old file.
    pub old_no: Option<u32>,
    /// 1-based line number in the new file.
    pub new_no: Option<u32>,
    pub text: String,
    /// Where the file is at the start of this line, for highlighting.
    pub state: State,
}

#[derive(Debug, Default)]
pub struct FileDiff {
    pub lines: Vec<DiffLine>,
    pub additions: u32,
    pub deletions: u32,
    /// Length in characters of the longest line, for the horizontal scroll width.
    pub max_chars: usize,
    /// Set instead of `lines` when the file can't be shown as text.
    pub note: Option<String>,
    /// The file's language, when it is highlighted.
    pub lang: Option<&'static Language>,
    /// The changed words of the lines that have some, by their index.
    pub words: HashMap<usize, Places>,
    /// How it was made: ignoring changes of whitespace, the whole file.
    pub options: Options,
    /// And some were there: lines shown as unchanged differ in whitespace.
    pub hides_space: bool,
    /// The rows side by side, made the first time they are drawn: read
    /// them with `pairs()`.
    pub sides: OnceLock<Vec<Pair>>,
    /// Where its changes are in one column, and side by side: read them
    /// with `changes()`.
    pub changed: [OnceLock<Vec<Changed>>; 2],
    /// The rows it was last drawn in: `diff_view::rows` keeps them.
    pub rows: Mutex<Option<Arc<Rows>>>,
}

/// Rows of a diff, one after the other, that add lines (or remove them).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Changed {
    pub added: bool,
    pub rows: Range<usize>,
}

/// A row of the diff side by side: the old file's line on the left and the
/// new file's on the right, by their place in `lines`. A hunk's header, and
/// a line that did not change, are both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pair {
    pub old: Option<usize>,
    pub new: Option<usize>,
}

/// The lines side by side: the lines removed in a change beside the lines
/// added in their place, in order, and blank where one side has more.
pub fn pairs(lines: &[DiffLine]) -> Vec<Pair> {
    let mut pairs = Vec::with_capacity(lines.len());
    let mut i = 0;
    while i < lines.len() {
        if matches!(lines[i].kind, LineKind::Hunk | LineKind::Context) {
            pairs.push(Pair { old: Some(i), new: Some(i) });
            i += 1;
            continue;
        }
        let (mut removed, mut added) = (Vec::new(), Vec::new());
        while let Some(line) = lines.get(i).filter(|line| matches!(line.kind, LineKind::Removed | LineKind::Added)) {
            if line.kind == LineKind::Removed { removed.push(i) } else { added.push(i) }
            i += 1;
        }
        for row in 0..removed.len().max(added.len()) {
            pairs.push(Pair { old: removed.get(row).copied(), new: added.get(row).copied() });
        }
    }
    pairs
}

/// How many lines a change adds and removes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lines {
    pub added: u32,
    pub removed: u32,
}

impl FileDiff {
    /// The rows side by side.
    pub fn pairs(&self) -> &[Pair] {
        self.sides.get_or_init(|| pairs(&self.lines))
    }

    /// Where the changes are, by row, as the diff is drawn: `sides` for side
    /// by side. None for a file that is all new or all gone, where they
    /// would say nothing.
    pub fn changes(&self, sides: bool) -> &[Changed] {
        self.changed[usize::from(sides)].get_or_init(|| {
            let mut changed: Vec<Changed> = Vec::new();
            // The last one of each kind, which the next row may go on.
            let mut last = [None, None];
            let mut add = |row: usize, i: usize| {
                let added = match self.lines[i].kind {
                    LineKind::Added => true,
                    LineKind::Removed => false,
                    LineKind::Hunk | LineKind::Context => return,
                };
                let last = &mut last[usize::from(added)];
                match last.map(|at: usize| &mut changed[at].rows) {
                    Some(rows) if rows.end == row => rows.end += 1,
                    _ => {
                        *last = Some(changed.len());
                        changed.push(Changed { added, rows: row..row + 1 });
                    }
                }
            };
            let one_kind = |kind: LineKind| self.lines.iter().all(|line| line.kind == kind || line.kind == LineKind::Hunk);
            if one_kind(LineKind::Added) || one_kind(LineKind::Removed) {
                return Vec::new();
            }
            if sides {
                for (row, pair) in self.pairs().iter().enumerate() {
                    pair.old.into_iter().chain(pair.new.filter(|_| pair.new != pair.old)).for_each(|i| add(row, i));
                }
            } else {
                (0..self.lines.len()).for_each(|i| add(i, i));
            }
            changed
        })
    }

    /// The row side by side that line `i` is in.
    pub fn pair_of(&self, i: usize) -> usize {
        self.pairs().iter().position(|pair| pair.old == Some(i) || pair.new == Some(i)).unwrap_or(i)
    }

    /// Highlight the lines as code of `path`'s language: each line gets the
    /// state its file (`old` or `new`) is in there.
    pub fn highlight(&mut self, path: &str, old: &[u8], new: &[u8]) {
        let Some(lang) = highlight::language(path) else {
            return;
        };
        if self.note.is_some() {
            return;
        }
        // A line's state needs only the lines above it: stop after the last
        // line the diff shows.
        let last = |no: fn(&DiffLine) -> Option<u32>| self.lines.iter().filter_map(no).max().unwrap_or(0) as usize;
        let (last_old, last_new) = (last(|l| l.old_no), last(|l| l.new_no));
        let states = |text: &[u8], last| highlight::line_states(lang, text.lines().take(last).map(String::from_utf8_lossy));
        let (old_states, new_states) = (states(old, last_old), states(new, last_new));
        let at = |states: &[State], no: Option<u32>| no.and_then(|n| states.get(n as usize - 1)).copied().unwrap_or_default();
        for line in &mut self.lines {
            line.state = match line.kind {
                LineKind::Hunk => State::Code,
                LineKind::Added => at(&new_states, line.new_no),
                LineKind::Removed | LineKind::Context => at(&old_states, line.old_no),
            };
        }
        self.lang = Some(lang);
    }
}

/// Files changed by `commit` compared with its first parent (or with an empty
/// tree for a root commit). Renames are detected as `git diff` does by default.
pub fn commit_changes(repo: &gix::Repository, commit: ObjectId) -> Result<Vec<FileChange>> {
    let commit = repo.find_commit(commit).context("commit not found")?;
    let new_tree = commit.tree()?;
    let old_tree = match commit.parent_ids().next() {
        Some(parent) => Some(repo.find_commit(parent)?.tree()?),
        None => None,
    };
    let mut files = tree_changes(repo, old_tree.as_ref(), &new_tree)?;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

/// Files that differ between two trees (`None`: an empty tree), unsorted.
pub fn tree_changes(repo: &gix::Repository, old: Option<&gix::Tree<'_>>, new: &gix::Tree<'_>) -> Result<Vec<FileChange>> {
    let changes = repo.diff_tree_to_tree(old, Some(new), None)?;
    Ok(changes.into_iter().filter_map(file_change).collect())
}

fn file_change(change: ChangeDetached) -> Option<FileChange> {
    let path = |p: &gix::bstr::BString| p.to_str_lossy().into_owned();
    let file = match change {
        ChangeDetached::Addition { location, entry_mode, id, .. } => {
            if entry_mode.is_tree() {
                return None;
            }
            FileChange {
                kind: ChangeKind::Added,
                path: path(&location),
                old_path: None,
                old_id: None,
                new_id: Some(id),
                is_submodule: entry_mode.is_commit(),
            }
        }
        ChangeDetached::Deletion { location, entry_mode, id, .. } => {
            if entry_mode.is_tree() {
                return None;
            }
            FileChange {
                kind: ChangeKind::Deleted,
                path: path(&location),
                old_path: None,
                old_id: Some(id),
                new_id: None,
                is_submodule: entry_mode.is_commit(),
            }
        }
        ChangeDetached::Modification { location, entry_mode, previous_id, id, .. } => {
            if entry_mode.is_tree() {
                return None;
            }
            FileChange {
                kind: ChangeKind::Modified,
                path: path(&location),
                old_path: None,
                old_id: Some(previous_id),
                new_id: Some(id),
                is_submodule: entry_mode.is_commit(),
            }
        }
        ChangeDetached::Rewrite { source_location, source_id, location, entry_mode, id, copy, .. } => {
            if entry_mode.is_tree() {
                return None;
            }
            FileChange {
                kind: if copy { ChangeKind::Copied } else { ChangeKind::Renamed },
                path: path(&location),
                old_path: Some(path(&source_location)),
                old_id: Some(source_id),
                new_id: Some(id),
                is_submodule: entry_mode.is_commit(),
            }
        }
    };
    Some(file)
}

/// Line diff of one changed file.
pub fn file_diff(repo: &gix::Repository, change: &FileChange, options: Options) -> Result<FileDiff> {
    if change.is_submodule {
        let describe = |id: Option<ObjectId>| id.map_or("(none)".to_string(), |id| id.to_hex_with_len(10).to_string());
        return Ok(note(format!(
            "Submodule pointer changed: {} → {}",
            describe(change.old_id),
            describe(change.new_id)
        )));
    }
    let (old, new) = sides(repo, change)?;
    Ok(diff_file(&change.path, &old, &new, options))
}

/// The file's text before and after the change; empty where it is not.
pub fn sides(repo: &gix::Repository, change: &FileChange) -> Result<(Vec<u8>, Vec<u8>)> {
    let read = |id: Option<ObjectId>| -> Result<Vec<u8>> {
        match id {
            Some(id) => Ok(repo.find_blob(id)?.detach().data),
            None => Ok(Vec::new()),
        }
    };
    Ok((read(change.old_id)?, read(change.new_id)?))
}

/// The lines of each of `items`, in their order, counted on all cores by
/// `count`; `None` for what has none, as a binary file. Empty once stopped.
pub fn count_lines<T: Sync>(handle: &gix::ThreadSafeRepository, items: &[T], stop: &Stop, count: impl Fn(&gix::Repository, &T) -> Option<Lines> + Sync) -> Vec<Option<Lines>> {
    let next = AtomicUsize::new(0);
    let work = || {
        let repo = handle.to_thread_local();
        let mut lines = Vec::new();
        while !stop.is_set() {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(i) else { break };
            lines.push((i, count(&repo, item)));
        }
        lines
    };
    let mut lines = vec![None; items.len()];
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..git::threads().min(items.len())).map(|_| scope.spawn(work)).collect();
        for (i, count) in workers.into_iter().flat_map(|worker| worker.join().expect("a counting thread panicked")) {
            lines[i] = count;
        }
    });
    if stop.is_set() { Vec::new() } else { lines }
}

/// For `count_lines`: the same numbers as the file's diff has.
pub fn file_lines(repo: &gix::Repository, change: &FileChange) -> Option<Lines> {
    if change.is_submodule {
        return None;
    }
    lines_between(&small_blob(repo, change.old_id)?, &small_blob(repo, change.new_id)?)
}

/// A file to count lines in; `None` if it is too large, which is found out
/// before it is read, as many are read at once.
pub fn small_blob(repo: &gix::Repository, id: Option<ObjectId>) -> Option<Vec<u8>> {
    let Some(id) = id else { return Some(Vec::new()) };
    let small = repo.find_header(id).ok()?.size() <= MAX_DIFF_BYTES as u64;
    small.then(|| repo.find_blob(id).ok().map(|blob| blob.detach().data))?
}

/// How many lines differ, if they are shown as text and some do.
pub fn lines_between(old: &[u8], new: &[u8]) -> Option<Lines> {
    if old.len().max(new.len()) > MAX_DIFF_BYTES || is_binary(old) || is_binary(new) || old == new {
        return None;
    }
    let input = InternedInput::new(byte_lines(old), byte_lines(new));
    let diff = Diff::compute(Algorithm::Histogram, &input);
    Some(Lines { added: diff.count_additions(), removed: diff.count_removals() })
}

/// Whether a line that the diff from `old` to `new` adds or removes is one
/// that `wanted` takes, given without its line ending. Never for a binary
/// or a very large file.
pub fn changes_a_line(old: &[u8], new: &[u8], wanted: impl Fn(&[u8]) -> bool) -> bool {
    if old.len().max(new.len()) > MAX_DIFF_BYTES || is_binary(old) || is_binary(new) || old == new {
        return false;
    }
    let input = InternedInput::new(byte_lines(old), byte_lines(new));
    let diff = Diff::compute(Algorithm::Histogram, &input);
    let line = |token| {
        let line: &[u8] = input.interner[token];
        let line = line.strip_suffix(b"\n").unwrap_or(line);
        line.strip_suffix(b"\r").unwrap_or(line)
    };
    let range = |range: std::ops::Range<u32>| range.start as usize..range.end as usize;
    diff.hunks().any(|hunk| input.before[range(hunk.before)].iter().chain(&input.after[range(hunk.after)]).any(|&token| wanted(line(token))))
}

/// `diff_bytes`, highlighted as code of `path`'s language, with the changed
/// words of its lines.
pub fn diff_file(path: &str, old: &[u8], new: &[u8], options: Options) -> FileDiff {
    let mut diff = diff_bytes_with(old, new, options);
    diff.highlight(path, old, new);
    diff.words = words::changed(&diff.lines);
    diff
}

/// Line diff of two file contents with `CONTEXT_LINES` lines of context.
#[cfg(test)]
pub fn diff_bytes(old: &[u8], new: &[u8]) -> FileDiff {
    diff_bytes_with(old, new, Options::default())
}

/// The same; with `ignore_space`, lines that differ only in their
/// whitespace (line endings too) are the same, and show as the old ones;
/// with `whole`, all the lines are context, in one hunk.
pub fn diff_bytes_with(old: &[u8], new: &[u8], options: Options) -> FileDiff {
    let Options { ignore_space, whole } = options;
    if old.len() > MAX_DIFF_BYTES || new.len() > MAX_DIFF_BYTES {
        return note("File is too large to show a diff.".into());
    }
    if is_binary(old) || is_binary(new) {
        return note("Binary file changed.".into());
    }
    if old == new {
        return note("No content changes (mode or rename only).".into());
    }

    let (old_lines, new_lines): (Vec<&[u8]>, Vec<&[u8]>) = (byte_lines(old).collect(), byte_lines(new).collect());
    fn key(line: &[u8], ignore_space: bool) -> Cow<'_, [u8]> {
        if ignore_space { Cow::Owned(line.iter().copied().filter(|b| !b.is_ascii_whitespace()).collect()) } else { Cow::Borrowed(line) }
    }
    let mut input = InternedInput::default();
    input.update_before(old_lines.iter().map(|line| key(line, ignore_space)));
    input.update_after(new_lines.iter().map(|line| key(line, ignore_space)));
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);
    let hunks: Vec<_> = diff.hunks().collect();

    let before_len = input.before.len() as u32;
    let (old_text, new_text) = (|i: u32| clean_line(old_lines[i as usize]), |i: u32| clean_line(new_lines[i as usize]));

    let mut out = FileDiff { additions: diff.count_additions(), deletions: diff.count_removals(), options, ..FileDiff::default() };
    // All of it is context around the changes, for the whole file.
    let context = if whole { before_len.max(input.after.len() as u32) } else { CONTEXT_LINES };
    if ignore_space {
        // The lines between the hunks are the same but for their whitespace.
        let (mut b, mut a) = (0, 0);
        for hunk in hunks.iter().map(|h| Some((h.before.clone(), h.after.clone()))).chain([None]) {
            let (to, next) = hunk.map_or((before_len, None), |(before, after)| (before.start, Some((before.end, after.end))));
            out.hides_space |= (b..to).any(|i| old_lines[i as usize] != new_lines[(a + i - b) as usize]);
            if let Some((next_b, next_a)) = next {
                (b, a) = (next_b, next_a);
            }
        }
        if hunks.is_empty() {
            out.note = Some("Only whitespace changed, which is not shown.".into());
            return out;
        }
    }

    // Group hunks whose context would touch or overlap, as `git diff` does.
    let mut groups: Vec<std::ops::Range<usize>> = Vec::new();
    for (i, hunk) in hunks.iter().enumerate() {
        match groups.last_mut() {
            Some(group) if hunk.before.start - hunks[group.end - 1].before.end <= 2 * context => group.end = i + 1,
            _ => groups.push(i..i + 1),
        }
    }

    for group in groups {
        let first = &hunks[group.start];
        let last = &hunks[group.end - 1];
        let start_before = first.before.start.saturating_sub(context);
        let start_after = first.after.start - (first.before.start - start_before);
        let end_before = (last.before.end + context).min(before_len);
        let end_after = last.after.end + (end_before - last.before.end);

        out.lines.push(DiffLine {
            kind: LineKind::Hunk,
            old_no: None,
            new_no: None,
            text: format!(
                "@@ -{} +{} @@",
                range_label(start_before, end_before),
                range_label(start_after, end_after)
            ),
            state: State::Code,
        });

        let (mut b, mut a) = (start_before, start_after);
        for hunk in &hunks[group] {
            while b < hunk.before.start {
                out.lines.push(DiffLine {
                    kind: LineKind::Context,
                    old_no: Some(b + 1),
                    new_no: Some(a + 1),
                    text: old_text(b),
                    state: State::Code,
                });
                b += 1;
                a += 1;
            }
            for i in hunk.before.clone() {
                out.lines.push(DiffLine {
                    kind: LineKind::Removed,
                    old_no: Some(i + 1),
                    new_no: None,
                    text: old_text(i),
                    state: State::Code,
                });
            }
            for i in hunk.after.clone() {
                out.lines.push(DiffLine {
                    kind: LineKind::Added,
                    old_no: None,
                    new_no: Some(i + 1),
                    text: new_text(i),
                    state: State::Code,
                });
            }
            b = hunk.before.end;
            a = hunk.after.end;
        }
        while b < end_before {
            out.lines.push(DiffLine {
                kind: LineKind::Context,
                old_no: Some(b + 1),
                new_no: Some(a + 1),
                text: old_text(b),
                state: State::Code,
            });
            b += 1;
            a += 1;
        }
    }

    out.max_chars = out.lines.iter().map(|l| whitespace::columns(&l.text)).max().unwrap_or(0);
    out
}

fn note(text: String) -> FileDiff {
    FileDiff { note: Some(text), ..FileDiff::default() }
}

fn is_binary(data: &[u8]) -> bool {
    data[..data.len().min(BINARY_PROBE_BYTES)].contains(&0)
}

/// `start,count` in 1-based numbers as in a unified diff header.
fn range_label(start: u32, end: u32) -> String {
    let count = end - start;
    let first = if count == 0 { start } else { start + 1 };
    format!("{first},{count}")
}

/// Drop the line ending; tabs stay, `whitespace.rs` draws them.
fn clean_line(line: &[u8]) -> String {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    line.to_str_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(diff: &FileDiff) -> String {
        diff.lines
            .iter()
            .map(|l| match l.kind {
                LineKind::Hunk => '@',
                LineKind::Context => ' ',
                LineKind::Added => '+',
                LineKind::Removed => '-',
            })
            .collect()
    }

    #[test]
    fn single_change_gets_context_and_numbers() {
        let old = b"1\n2\n3\n4\n5\n6\n7\n8\n9\n";
        let new = b"1\n2\n3\n4\nfive\n6\n7\n8\n9\n";
        let diff = diff_bytes(old, new);
        assert_eq!(kinds(&diff), "@   -+   ");
        assert_eq!(diff.lines[0].text, "@@ -2,7 +2,7 @@");
        assert_eq!((diff.additions, diff.deletions), (1, 1));
        let removed = &diff.lines[4];
        assert_eq!((removed.old_no, removed.new_no, removed.text.as_str()), (Some(5), None, "5"));
        let added = &diff.lines[5];
        assert_eq!((added.old_no, added.new_no, added.text.as_str()), (None, Some(5), "five"));
    }

    #[test]
    fn distant_changes_make_two_hunks() {
        let old: String = (1..=30).map(|i| format!("{i}\n")).collect();
        let new = old.replace("\n3\n", "\nthree\n").replace("\n27\n", "\ntwenty-seven\n");
        let diff = diff_bytes(old.as_bytes(), new.as_bytes());
        assert_eq!(diff.lines.iter().filter(|l| l.kind == LineKind::Hunk).count(), 2);
    }

    #[test]
    fn counts_the_lines_of_every_file_as_its_diff_does() {
        use crate::worktree::tests_support::{git, temp_repo};
        let (_tmp, dir) = temp_repo();
        let write = |name: &str, text: &[u8]| std::fs::write(dir.join(name), text).unwrap();
        for name in ["changed", "gone", "old-name"] {
            write(name, format!("{name}\none\ntwo\nthree\nfour\n").as_bytes());
        }
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-q", "-m", "first"]);
        write("changed", b"changed\none\n2\nthree\nfour\nfive\n");
        std::fs::remove_file(dir.join("gone")).unwrap();
        git(&dir, &["mv", "old-name", "same-text"]);
        write("new", b"a\nb");
        write("picture", b"\0\x01\n");
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "second"]);

        let handle = gix::open(&dir).unwrap().into_sync();
        let repo = handle.to_thread_local();
        let files = commit_changes(&repo, repo.head_id().unwrap().detach()).unwrap();
        let count = |stop: &Stop| count_lines(&handle, &files, stop, file_lines);
        let lines = count(&Stop::default());
        let of = |name: &str| files.iter().position(|file| file.path == name).and_then(|i| lines[i]).map(|lines| (lines.added, lines.removed));
        assert_eq!((files.len(), lines.len()), (5, 5));
        assert_eq!((of("changed"), of("gone"), of("new")), (Some((2, 1)), Some((0, 5)), Some((2, 0))));
        assert_eq!((of("same-text"), of("picture")), (None, None));
        for (file, lines) in files.iter().zip(&lines) {
            let diff = file_diff(&repo, file, Options::default()).unwrap();
            let shown = diff.note.is_none().then_some(Lines { added: diff.additions, removed: diff.deletions });
            assert_eq!(*lines, shown, "{}", file.path);
        }
        let stopped = Stop::default();
        stopped.set();
        assert!(count(&stopped).is_empty());
    }

    #[test]
    fn new_file_is_all_additions() {
        let diff = diff_bytes(b"", b"a\r\n\t\t\t\tb\n");
        assert_eq!(kinds(&diff), "@++");
        assert_eq!(diff.lines[0].text, "@@ -0,0 +1,2 @@");
        // Tabs stay, and are four columns wide.
        assert_eq!(diff.lines[2].text, "\t\t\t\tb");
        assert_eq!(diff.max_chars, 17);
    }

    #[test]
    fn whitespace_can_be_ignored() {
        let old = b"fn a() {\n    one();\n    two();\n}\nb\n";
        let new = b"fn a() {\n\tone();\n    two( );\n}\nc\n";
        assert_eq!(kinds(&diff_bytes(old, new)), "@ --++ -+");
        let diff = diff_bytes_with(old, new, Options::IGNORE_SPACE);
        assert_eq!(kinds(&diff), "@   -+");
        assert!(diff.options.ignore_space && diff.hides_space);
        assert_eq!(diff.lines[1].text, "    one();", "the old line");
        assert_eq!((diff.additions, diff.deletions), (1, 1));
        // A change of whitespace in a changed line is not hidden.
        let diff = diff_bytes_with(b"a\nb\n", b"a\n b x\n", Options::IGNORE_SPACE);
        assert!(!diff.hides_space);
        // Line endings are whitespace.
        let diff = diff_bytes_with(b"a\nb\n", b"a \r\nb\r\n", Options::IGNORE_SPACE);
        assert!(diff.lines.is_empty() && diff.hides_space && diff.note.is_some());
    }

    #[test]
    fn the_whole_file_is_one_hunk() {
        let old: String = (1..=20).map(|n| format!("{n}\n")).collect();
        let new = old.replacen("1\n2\n", "1\ntwo\n", 1).replace("18\n", "eighteen\n");
        assert_eq!(kinds(&diff_bytes(old.as_bytes(), new.as_bytes())).matches('@').count(), 2);
        let diff = diff_bytes_with(old.as_bytes(), new.as_bytes(), Options::WHOLE);
        assert_eq!(kinds(&diff).matches('@').count(), 1);
        assert_eq!(diff.lines[0].text, "@@ -1,20 +1,20 @@");
        assert_eq!(diff.lines.len(), 1 + 20 + 2, "every line, and both old ones");
        assert_eq!((diff.lines[1].text.as_str(), diff.lines.last().unwrap().text.as_str()), ("1", "20"));
        // A file that grows at its end.
        let diff = diff_bytes_with(b"a\n", b"a\nb\nc\nd\ne\n", Options::WHOLE);
        assert_eq!(kinds(&diff), "@ ++++");
    }

    #[test]
    fn says_which_rows_change() {
        let changes = |old: &str, new: &str, sides: bool| {
            let diff = diff_bytes(old.as_bytes(), new.as_bytes());
            diff.changes(sides).iter().map(|c| format!("{}{:?}", if c.added { "+" } else { "-" }, c.rows)).collect::<Vec<_>>().join(" ")
        };
        // Header, 1, -a -b +A +B +C, 2, +D.
        let (old, new) = ("1\na\nb\n2\n", "1\nA\nB\nC\n2\nD\n");
        assert_eq!(changes(old, new, false), "-2..4 +4..7 +8..9");
        assert_eq!(changes(old, new, true), "-2..4 +2..5 +6..7");
        assert_eq!(changes("", new, false), "", "all of it is new");
        assert_eq!(changes(old, "", true), "");
        assert_eq!(changes(old, old, false), "");
    }

    #[test]
    fn pairs_removed_lines_with_the_added_ones() {
        let diff = diff_bytes(b"a\nb\nc\nd\ne\n", b"a\nB\nC\nD\nd\nX\n");
        assert_eq!(kinds(&diff), "@ --+++ -+");
        let shown: Vec<String> = diff
            .pairs()
            .iter()
            .map(|pair| {
                let text = |at: Option<usize>| at.map_or("_", |at| diff.lines[at].text.as_str());
                format!("{}|{}", text(pair.old), text(pair.new))
            })
            .collect();
        let hunk = &diff.lines[0].text;
        assert_eq!(shown, [format!("{hunk}|{hunk}"), "a|a".into(), "b|B".into(), "c|C".into(), "_|D".into(), "d|d".into(), "e|X".into()]);
        // "D", the seventh line, is in the fifth row; "d" in the sixth, "X" the last.
        assert_eq!((diff.pair_of(6), diff.pair_of(7), diff.pair_of(9)), (4, 5, 6));
        // Only added, then only removed.
        let diff = diff_bytes(b"a\nb\n", b"x\na\n");
        assert_eq!(diff.pairs().iter().filter(|pair| pair.old.is_none() || pair.new.is_none()).count(), 2);
    }

    #[test]
    fn lines_get_the_state_of_their_file() {
        // Line 2 of the old file is inside a block comment; line 3 of the new one is too.
        let old = b"a();\n/* x\nb();\n*/\n";
        let new = b"a();\n/* x\nb();\nc();\n*/\n";
        let diff = diff_file("src/x.rs", old, new, Options::default());
        assert_eq!(diff.lang.unwrap().name, "Rust");
        let added = diff.lines.iter().find(|l| l.kind == LineKind::Added).unwrap();
        assert_eq!((added.text.as_str(), added.state), ("c();", State::Comment(1)));
        let first = diff.lines.iter().find(|l| l.old_no == Some(1)).unwrap();
        assert_eq!(first.state, State::Code);
        assert!(diff_file("notes.unknown", old, new, Options::default()).lang.is_none());
    }

    #[test]
    fn binary_and_identical_files_get_a_note() {
        assert!(diff_bytes(b"a\0b", b"c").note.is_some());
        assert!(diff_bytes(b"same\n", b"same\n").note.is_some());
    }
}
