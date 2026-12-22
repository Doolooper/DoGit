//! One file's history across renames, a folder's history, and a file's blame (`git blame
//! --porcelain`). Both through the `git` CLI: gix's blame would add its size
//! to the binary, and git's rename detection is what users know. UI-free;
//! `view.rs` and `blame_view.rs` draw them.
//!
//! The history is not one `git log --follow`: that cannot use the
//! changed-path filters of the commit-graph, and took 7 to 12 seconds where a
//! log of one name takes 0.5 (78,802 commits, step 42). So it is a log of one
//! name at a time, and `--follow` only on a commit that brought the name in,
//! to learn whether it was a rename and from what.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{Context, Result, bail};
use gix::ObjectId;

use crate::highlight::{self, Language, State};
use crate::worktree::{git_command, run_git};

/// More renames than this in one file's history are taken for a loop.
const MOST_RENAMES: usize = 100;

/// Up to this many commits are asked about one by one, whether a rename was
/// made on them (60 ms each); more are found in a log (450 ms; 78,802
/// commits).
const ASKED_ONE_BY_ONE: usize = 6;

/// The commits that changed a file, newest first, each with the file's path
/// in that commit (it differs before a rename): what `git log --follow`
/// shows, a name at a time.
///
/// Each name's commits come from a log of that name alone, with
/// `--full-history --no-merges` as `--follow` prunes no side branch (the name
/// changes on the way) and shows no merge. The newest commit that brought the
/// name in by a rename ends it: of the name's other commits, those it was
/// made on are an earlier life of the name, and the old name goes on from
/// there. By ancestry, not by place in the log, as commits may be dated
/// before the commits they were made on.
#[cfg_attr(not(test), allow(dead_code))]
pub fn log(repo: &Path, from: ObjectId, path: &str) -> Result<Vec<(ObjectId, String)>> {
    log_in_parts(repo, from, path, |_| true)
}

/// The commits that changed a file below `folder`, newest first, each with
/// the first such file: the one shown when the commit is selected. As `git
/// log -- folder` shows them, without merges; files moved in from elsewhere
/// count from the move.
pub fn folder_log(repo: &Path, from: ObjectId, folder: &str) -> Result<Vec<(ObjectId, String)>> {
    let below = format!("{}/", folder.trim_end_matches('/'));
    let out = run_git(repo, &["-c", "core.quotePath=false", "log", "--no-merges", "--format=%x01%H", "--name-only", &from.to_string(), "--", &below], None)?;
    Ok(parse_folder_log(&out, folder))
}

fn parse_folder_log(out: &str, folder: &str) -> Vec<(ObjectId, String)> {
    out.split('\u{1}')
        .filter_map(|entry| {
            let mut lines = entry.lines();
            let id = ObjectId::from_hex(lines.next()?.trim().as_bytes()).ok()?;
            let file = lines.map(str::trim).find(|line| !line.is_empty()).unwrap_or(folder);
            Some((id, file.to_string()))
        })
        .collect()
}

/// `log`, which hands what it has to `part` before it reads each older
/// name, so that the newer commits can be shown meanwhile. It stops when
/// `part` says false: nobody waits for the rest.
pub fn log_in_parts(repo: &Path, from: ObjectId, path: &str, mut part: impl FnMut(&[(ObjectId, String)]) -> bool) -> Result<Vec<(ObjectId, String)>> {
    let mut entries = Vec::new();
    let (mut from, mut path) = (from.to_string(), path.to_string());
    for _ in 0..MOST_RENAMES {
        let mut commits = one_name(repo, &from, &path)?;
        let mut renamed = None;
        for (i, &(id, added)) in commits.iter().enumerate() {
            if added && let Some(old) = renamed_from(repo, id, &path)? {
                renamed = Some((i, id, old));
                break;
            }
        }
        if let Some((i, id, _)) = &renamed {
            let later = commits.split_off(i + 1);
            if !later.is_empty() {
                let before = made_before(repo, *id, &path, &later)?;
                commits.extend(later.into_iter().filter(|(id, _)| !before.contains(id)));
            }
        }
        entries.extend(commits.iter().map(|&(id, _)| (id, path.clone())));
        let Some((_, id, old)) = renamed else { break };
        if !part(&entries) {
            break;
        }
        // A rename has a parent to come from.
        (from, path) = (format!("{id}^"), old);
    }
    Ok(entries)
}

/// Of the commits of `path` in `later`, those that `renamed` was made on.
fn made_before(repo: &Path, renamed: ObjectId, path: &str, later: &[(ObjectId, bool)]) -> Result<HashSet<ObjectId>> {
    if later.len() > ASKED_ONE_BY_ONE {
        return Ok(one_name(repo, &format!("{renamed}^"), path)?.into_iter().map(|(id, _)| id).collect());
    }
    let mut before = HashSet::new();
    for &(id, _) in later {
        if is_ancestor(repo, id, renamed)? {
            before.insert(id);
        }
    }
    Ok(before)
}

/// Whether `commit` is in the history of `of`. Git says no by its exit code.
fn is_ancestor(repo: &Path, commit: ObjectId, of: ObjectId) -> Result<bool> {
    let (commit, of) = (commit.to_string(), of.to_string());
    let args = ["merge-base", "--is-ancestor", &commit, &of];
    let logged = crate::gitlog::started(repo, &args);
    let out = git_command(repo, &args).output().context("could not start git")?;
    // "No" is exit code 1: an answer, not a failure.
    crate::gitlog::finished(logged, matches!(out.status.code(), Some(0 | 1)), &out.stdout, &out.stderr);
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => bail!("git merge-base failed: {}", String::from_utf8_lossy(&out.stderr).trim()),
    }
}

/// The commits that changed `path` under that name, back from `from`, and
/// whether each added it.
fn one_name(repo: &Path, from: &str, path: &str) -> Result<Vec<(ObjectId, bool)>> {
    let args = ["-c", "core.quotePath=false", "log", "--full-history", "--no-merges", "--format=%x01%H", "--name-status", from, "--", path];
    Ok(parse_one_name(&run_git(repo, &args, None)?))
}

/// Parse `git log --format=%x01%H --name-status -- <path>`: each commit, and
/// whether it added the file. A merge has no status line.
fn parse_one_name(out: &str) -> Vec<(ObjectId, bool)> {
    let records = out.split('\u{1}').filter(|r| !r.trim().is_empty());
    let commits = records.filter_map(|record| {
        let mut lines = record.lines();
        let id = ObjectId::from_hex(lines.next()?.trim().as_bytes()).ok()?;
        Some((id, lines.any(|line| line.starts_with('A') && line.contains('\t'))))
    });
    commits.collect()
}

/// The name `path` had before `commit`, if the commit renamed or copied it:
/// git's own detection for that one commit, looking for this file alone.
fn renamed_from(repo: &Path, commit: ObjectId, path: &str) -> Result<Option<String>> {
    let commit = commit.to_string();
    let out = run_git(repo, &["-c", "core.quotePath=false", "log", "-1", "--follow", "--format=", "--name-status", &commit, "--", path], None)?;
    Ok(parse_rename(&out, path))
}

/// The old name in "R097\told\tnew" when new is `path`, or in "C100\t…":
/// `--follow` goes on from a copy too, when the file came in as one.
fn parse_rename(out: &str, path: &str) -> Option<String> {
    out.lines().find_map(|line| {
        let fields: Vec<&str> = line.split('\t').collect();
        let moved = fields.len() == 3 && (fields[0].starts_with('R') || fields[0].starts_with('C'));
        (moved && fields[2] == path).then(|| fields[1].to_string())
    })
}

/// The whole history in one `git log --follow`, as it was before step 42:
/// what `log` is compared with.
#[cfg(test)]
pub fn log_follow(repo: &Path, from: ObjectId, path: &str) -> Result<Vec<(ObjectId, String)>> {
    let from = from.to_string();
    let out = run_git(
        repo,
        &["-c", "core.quotePath=false", "log", "--follow", "--format=%x01%H", "--name-status", &from, "--", path],
        None,
    )?;
    Ok(parse_log(&out, path))
}

/// Parse `git log --follow --format=%x01%H --name-status` output. A commit
/// without a status line (a merge) keeps the path of the commit after it.
#[cfg(test)]
fn parse_log(out: &str, path: &str) -> Vec<(ObjectId, String)> {
    let mut entries = Vec::new();
    let mut current = path.to_string();
    for record in out.split('\u{1}').filter(|r| !r.trim().is_empty()) {
        let mut lines = record.lines();
        let Some(id) = lines.next().and_then(|hex| ObjectId::from_hex(hex.trim().as_bytes()).ok()) else {
            continue;
        };
        let mut here = current.clone();
        let mut before = None;
        for line in lines.filter(|l| l.contains('\t')) {
            let fields: Vec<&str> = line.split('\t').collect();
            // "M\tpath", or "R100\told\tnew" for a rename: older commits use the old name.
            here = fields.last().unwrap_or(&"").to_string();
            if fields[0].starts_with('R') && fields.len() == 3 {
                before = Some(fields[1].to_string());
            }
        }
        entries.push((id, here.clone()));
        current = before.unwrap_or(here);
    }
    entries
}

/// A commit that wrote lines of the blamed file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlameCommit {
    pub id: ObjectId,
    pub author: String,
    /// Author time, seconds since the Unix epoch, and its UTC offset in seconds.
    pub time: i64,
    pub offset: i32,
    pub summary: String,
}

/// One line of the file and the commit (an index into `Blame::commits`) that last changed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlameLine {
    pub commit: usize,
    pub text: String,
    /// Where the file is at the start of this line, for highlighting.
    pub state: State,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Blame {
    pub commits: Vec<BlameCommit>,
    pub lines: Vec<BlameLine>,
    /// The longest line, in characters, for the horizontal scroll width.
    pub max_chars: usize,
    /// The first line that is that long.
    pub widest: usize,
    /// The file's language, when it is highlighted.
    pub lang: Option<&'static Language>,
}

/// Blame `path` as it is in commit `at`, or with `None` as it is in the
/// working copy: git takes a file that is staged as new or renamed from the
/// index, and gives the lines that are not committed yet the commit
/// `ObjectId::null()`.
pub fn blame(repo: &Path, at: Option<ObjectId>, path: &str) -> Result<Blame> {
    let at = at.map(|at| at.to_string());
    let mut args = vec!["blame", "--porcelain"];
    args.extend(at.as_deref());
    args.extend(["--", path]);
    let out = run_git(repo, &args, None).context("git blame failed")?;
    Ok(highlighted(parse_blame(&out), path))
}

/// The blame of a file git does not know yet: every line not committed.
pub fn blame_untracked(repo: &Path, path: &str) -> Result<Blame> {
    let bytes = std::fs::read(repo.join(path)).with_context(|| format!("Cannot read {path}"))?;
    let commit = BlameCommit { id: ObjectId::null(gix::hash::Kind::Sha1), author: "Not Committed Yet".into(), time: 0, offset: 0, summary: String::new() };
    let mut blame = Blame { commits: vec![commit], ..Default::default() };
    for line in String::from_utf8_lossy(&bytes).lines() {
        blame.push(0, line);
    }
    Ok(highlighted(blame, path))
}

impl Blame {
    /// Add a line; its tabs stay, `whitespace.rs` draws them.
    fn push(&mut self, commit: usize, text: &str) {
        let columns = crate::whitespace::columns(text);
        if columns > self.max_chars {
            (self.max_chars, self.widest) = (columns, self.lines.len());
        }
        self.lines.push(BlameLine { commit, text: text.to_string(), state: State::Code });
    }
}

fn highlighted(mut blame: Blame, path: &str) -> Blame {
    if let Some(lang) = highlight::language(path) {
        let states = highlight::line_states(lang, blame.lines.iter().map(|l| l.text.as_str()));
        for (line, state) in blame.lines.iter_mut().zip(states) {
            line.state = state;
        }
        blame.lang = Some(lang);
    }
    blame
}

/// Parse `git blame --porcelain`: per line a header `<sha> <orig> <final>
/// [<count>]`, the commit's details the first time it appears, then the line
/// itself after a tab.
pub fn parse_blame(out: &str) -> Blame {
    let mut blame = Blame::default();
    let mut index: HashMap<ObjectId, usize> = HashMap::new();
    let mut current: Option<usize> = None;
    for line in out.lines() {
        if let Some(text) = line.strip_prefix('\t') {
            if let Some(commit) = current {
                blame.push(commit, text);
            }
            continue;
        }
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        if key.len() >= 40
            && key.bytes().all(|b| b.is_ascii_hexdigit())
            && let Ok(id) = ObjectId::from_hex(key.as_bytes())
        {
            let next = blame.commits.len();
            let i = *index.entry(id).or_insert(next);
            if i == next {
                blame.commits.push(BlameCommit { id, author: String::new(), time: 0, offset: 0, summary: String::new() });
            }
            current = Some(i);
            continue;
        }
        let Some(commit) = current.map(|i| &mut blame.commits[i]) else {
            continue;
        };
        match key {
            "author" => commit.author = value.to_string(),
            "author-time" => commit.time = value.parse().unwrap_or(0),
            "author-tz" => commit.offset = parse_tz(value),
            "summary" => commit.summary = value.to_string(),
            _ => {}
        }
    }
    blame
}

/// "+0130" → 5400 seconds.
fn parse_tz(tz: &str) -> i32 {
    let (sign, digits) = match tz.as_bytes().first() {
        Some(b'-') => (-1, &tz[1..]),
        Some(b'+') => (1, &tz[1..]),
        _ => (1, tz),
    };
    let n: i32 = digits.parse().unwrap_or(0);
    sign * ((n / 100) * 3600 + (n % 100) * 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::tests_support::{git, temp_repo};

    const A: &str = "1111111111111111111111111111111111111111";
    const B: &str = "2222222222222222222222222222222222222222";
    const C: &str = "3333333333333333333333333333333333333333";

    fn id(hex: &str) -> ObjectId {
        ObjectId::from_hex(hex.as_bytes()).unwrap()
    }

    #[test]
    fn log_follows_renames() {
        let out = format!("\u{1}{A}\n\nM\tsrc/new.rs\n\u{1}{B}\n\nR087\tsrc/old.rs\tsrc/new.rs\n\u{1}{C}\n\nA\tsrc/old.rs\n");
        assert_eq!(
            parse_log(&out, "src/new.rs"),
            vec![(id(A), "src/new.rs".into()), (id(B), "src/new.rs".into()), (id(C), "src/old.rs".into())]
        );
        // A merge without a status line keeps the newer path.
        let out = format!("\u{1}{A}\n\u{1}{B}\n\nM\ta.txt\n");
        assert_eq!(parse_log(&out, "a.txt"), vec![(id(A), "a.txt".into()), (id(B), "a.txt".into())]);
    }

    #[test]
    fn a_folders_log_names_a_file_in_each_commit() {
        let out = format!("\u{1}{A}\n\nsrc/b.rs\nsrc/a.rs\n\u{1}{B}\n\nsrc/c.rs\n");
        assert_eq!(parse_folder_log(&out, "src"), vec![(id(A), "src/b.rs".into()), (id(B), "src/c.rs".into())]);

        let (_tmp, repo) = temp_repo();
        let commit = |file: &str, message: &str| {
            let path = repo.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, message).unwrap();
            git(&repo, &["add", "-A"]);
            git(&repo, &["commit", "-q", "-m", message]);
        };
        commit("src/a.txt", "one");
        commit("doc/b.txt", "two");
        commit("src/deep/c.txt", "three");
        commit("srcx/d.txt", "four");
        let head = id(git(&repo, &["rev-parse", "HEAD"]).trim());
        let summaries = |folder: &str| -> Vec<(String, String)> {
            folder_log(&repo, head, folder).unwrap().into_iter().map(|(commit, file)| (git(&repo, &["log", "-1", "--format=%s", &commit.to_string()]).trim().to_string(), file)).collect()
        };
        assert_eq!(summaries("src"), [("three".into(), "src/deep/c.txt".into()), ("one".into(), "src/a.txt".into())], "not srcx");
        assert_eq!(summaries("src/deep/"), [("three".to_string(), "src/deep/c.txt".to_string())]);
        assert!(summaries("gone").is_empty());
    }

    #[test]
    fn a_log_of_one_name_says_which_commit_added_it() {
        // A merge has no status line.
        let out = format!("\u{1}{A}\n\nM\tnew.rs\n\u{1}{B}\n\u{1}{C}\n\nA\tnew.rs\n");
        assert_eq!(parse_one_name(&out), vec![(id(A), false), (id(B), false), (id(C), true)]);
        assert_eq!(parse_one_name(""), vec![]);
    }

    #[test]
    fn a_rename_names_the_file_before() {
        assert_eq!(parse_rename("R087\tsrc/old.rs\tsrc/new.rs\n", "src/new.rs").as_deref(), Some("src/old.rs"));
        assert_eq!(parse_rename("C100\tsrc/old.rs\tsrc/new.rs\n", "src/new.rs").as_deref(), Some("src/old.rs"));
        // Added, not renamed; or another file renamed.
        assert_eq!(parse_rename("A\tsrc/new.rs\n", "src/new.rs"), None);
        assert_eq!(parse_rename("R100\ta\tb\n", "src/new.rs"), None);
    }

    #[test]
    fn follows_renames_as_git_log_follow_does() {
        let (_tmp, dir) = temp_repo();
        let dir = dir.as_path();
        let write = |file: &str, text: &str| {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        // A second apart: git's walk by date has no order to keep between
        // commits of the same second, and `--follow` then loses names.
        let time = std::cell::Cell::new(1_700_000_000);
        let dated = |args: &[&str]| {
            time.set(time.get() + 1);
            let out = git_command(dir, args).env("GIT_COMMITTER_DATE", format!("{} +0000", time.get())).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        };
        let commit = |message: &str| {
            git(dir, &["add", "-A"]);
            dated(&["commit", "-q", "-m", message]);
            id(git(dir, &["rev-parse", "HEAD"]).trim())
        };
        // Each change adds a line, so that git takes a move for a rename.
        let lines = |n: usize, tail: &str| (0..n).map(|i| format!("line {i} of the file\n")).collect::<String>() + tail;
        // An earlier life of the last name, which is another file.
        write("dir/c.txt", "something else\n");
        commit("another c");
        std::fs::remove_file(dir.join("dir/c.txt")).unwrap();
        commit("c gone");
        write("a.txt", &lines(20, ""));
        commit("add a");
        write("a.txt", &lines(21, ""));
        commit("edit a");
        // Gone and back under the same name: still the same history.
        std::fs::remove_file(dir.join("a.txt")).unwrap();
        commit("delete a");
        write("a.txt", &lines(22, ""));
        commit("back again");
        git(dir, &["mv", "a.txt", "b.txt"]);
        write("b.txt", &lines(22, "b\n"));
        commit("rename to b, a little changed");
        git(dir, &["checkout", "-q", "-b", "side"]);
        write("b.txt", &lines(23, "b\n"));
        commit("on the side");
        // Away and back on the side: nothing changed, as a plain log sees it.
        git(dir, &["mv", "b.txt", "b2.txt"]);
        commit("away");
        git(dir, &["mv", "b2.txt", "b.txt"]);
        commit("and back");
        git(dir, &["checkout", "-q", "-"]);
        write("other.txt", "x\n");
        commit("unrelated");
        dated(&["merge", "-q", "--no-ff", "-m", "merge side", "side"]);
        std::fs::create_dir_all(dir.join("dir")).unwrap();
        git(dir, &["mv", "b.txt", "dir/c.txt"]);
        let moved = commit("move to dir/c");
        write("dir/c.txt", &lines(23, "b\nc\n"));
        let last = commit("edit c");

        // The same commits under the same names; the real repository's test
        // checks their order.
        for (from, path) in [(last, "dir/c.txt"), (moved, "dir/c.txt"), (last, "other.txt")] {
            let sorted = |mut entries: Vec<(ObjectId, String)>| {
                entries.sort();
                entries
            };
            let ours = log(dir, from, path).unwrap();
            assert_eq!(sorted(ours), sorted(log_follow(dir, from, path).unwrap()), "{path} from {from}");
        }
        let history = log(dir, last, "dir/c.txt").unwrap();
        let names: Vec<&str> = history.iter().map(|(_, path)| path.as_str()).collect();
        assert!(names.contains(&"a.txt") && names.contains(&"b2.txt") && names[0] == "dir/c.txt", "{names:?}");
        let messages: Vec<String> = history.iter().map(|(id, _)| git(dir, &["log", "-1", "--format=%s", &id.to_string()]).trim().to_string()).collect();
        assert!(!messages.iter().any(|m| m == "another c" || m == "c gone"), "{messages:?}");
    }

    #[test]
    fn hands_over_the_newer_names_first() {
        let (_tmp, dir) = temp_repo();
        let dir = dir.as_path();
        let commit = |message: &str| {
            git(dir, &["add", "-A"]);
            git(dir, &["commit", "-q", "-m", message]);
            id(git(dir, &["rev-parse", "HEAD"]).trim())
        };
        std::fs::write(dir.join("a.txt"), "one\ntwo\nthree\n").unwrap();
        commit("add");
        git(dir, &["mv", "a.txt", "b.txt"]);
        commit("to b");
        git(dir, &["mv", "b.txt", "c.txt"]);
        let last = commit("to c");
        let mut parts = Vec::new();
        let whole = log_in_parts(dir, last, "c.txt", |so_far| {
            parts.push(so_far.len());
            true
        })
        .unwrap();
        // Before b.txt and before a.txt; the whole after them.
        assert_eq!((parts, whole.len()), (vec![1, 2], 3));
        // Nobody waits: it stops.
        let stopped = log_in_parts(dir, last, "c.txt", |_| false).unwrap();
        assert_eq!(stopped.len(), 1);
    }

    /// With `DOGIT_TEST_REPO` and `DOGIT_TEST_FILE` (several, split by `;`):
    /// `log` against `git log --follow` from HEAD, and how long each takes.
    /// All that `log` shows, `--follow` shows too, with the same names. In
    /// branched history `--follow` can also wander to another file without a
    /// rename that leads there; what it has more is printed.
    #[test]
    #[ignore]
    fn as_git_log_follow_on_a_real_repository() {
        let (Ok(repo), Ok(files)) = (std::env::var("DOGIT_TEST_REPO"), std::env::var("DOGIT_TEST_FILE")) else {
            panic!("set DOGIT_TEST_REPO and DOGIT_TEST_FILE");
        };
        let repo = Path::new(&repo);
        let head = id(git(repo, &["rev-parse", "HEAD"]).trim());
        for file in files.split(';').filter(|f| !f.is_empty()) {
            let start = std::time::Instant::now();
            let ours = log(repo, head, file).unwrap();
            let fast = start.elapsed();
            let start = std::time::Instant::now();
            let follow = log_follow(repo, head, file).unwrap();
            let slow = start.elapsed();
            let names = ours.iter().map(|(_, path)| path.as_str()).collect::<HashSet<_>>().len();
            println!("{file}: {} commits under {names} names in {fast:?}; git log --follow {} in {slow:?}", ours.len(), follow.len());
            let missing: Vec<_> = ours.iter().filter(|entry| !follow.contains(entry)).collect();
            assert!(missing.is_empty(), "{file}: not in --follow {missing:?}");
            // In the same order.
            let kept: Vec<_> = follow.iter().filter(|entry| ours.contains(entry)).collect();
            assert!(kept.iter().copied().eq(ours.iter()), "{file}: in another order");
            let more: HashSet<&str> = follow.iter().filter(|entry| !ours.contains(entry)).map(|(_, path)| path.as_str()).collect();
            if !more.is_empty() {
                println!("  --follow has {} more, under {more:?}", follow.len() - ours.len());
            }
        }
    }

    #[test]
    fn blame_porcelain() {
        let out = format!(
            "{A} 1 1 2\nauthor Ann\nauthor-mail <a@x>\nauthor-time 1700000000\nauthor-tz +0130\nsummary First\nfilename f\n\tone\n\
             {A} 2 2\n\ttwo\tTab\n\
             {B} 3 3 1\nauthor Bob\nauthor-time 1700000100\nauthor-tz -0500\nsummary Second\nboundary\nfilename f\n\tthree\n"
        );
        let blame = parse_blame(&out);
        assert_eq!(blame.commits.len(), 2);
        assert_eq!(
            blame.commits[0],
            BlameCommit { id: id(A), author: "Ann".into(), time: 1_700_000_000, offset: 5400, summary: "First".into() }
        );
        assert_eq!(blame.commits[1].offset, -5 * 3600);
        let lines: Vec<(usize, &str)> = blame.lines.iter().map(|l| (l.commit, l.text.as_str())).collect();
        assert_eq!(lines, vec![(0, "one"), (0, "two\tTab"), (1, "three")]);
        assert_eq!((blame.max_chars, blame.widest), (10, 1));
    }

    #[test]
    fn real_history_and_blame() {
        let (_tmp, dir) = temp_repo();
        let dir = dir.as_path();
        let commit = |message: &str| {
            git(dir, &["add", "-A"]);
            git(dir, &["commit", "-q", "-m", message]);
            id(git(dir, &["rev-parse", "HEAD"]).trim())
        };
        std::fs::write(dir.join("old.txt"), "one\ntwo\nthree\nfour\nfive\n").unwrap();
        let first = commit("first");
        std::fs::write(dir.join("other.txt"), "x\n").unwrap();
        commit("unrelated");
        git(dir, &["mv", "old.txt", "new.txt"]);
        let renamed = commit("rename");
        std::fs::write(dir.join("new.txt"), "one\nTWO\nthree\nfour\nfive\n").unwrap();
        let edit = commit("edit");

        let history = log(dir, edit, "new.txt").unwrap();
        assert_eq!(
            history,
            vec![(edit, "new.txt".into()), (renamed, "new.txt".into()), (first, "old.txt".into())]
        );
        // From an older commit: only what led there.
        assert_eq!(log(dir, renamed, "new.txt").unwrap().len(), 2);

        let blame = blame(dir, Some(edit), "new.txt").unwrap();
        let by: Vec<(&str, &str)> =
            blame.lines.iter().map(|l| (blame.commits[l.commit].summary.as_str(), l.text.as_str())).collect();
        assert_eq!(by, vec![("first", "one"), ("edit", "TWO"), ("first", "three"), ("first", "four"), ("first", "five")]);
        assert_eq!(blame.commits.iter().find(|c| c.id == first).unwrap().author, "DoGit Test");
    }

    /// Lines by commit id, with "-" for those not committed yet.
    fn blamed(blame: &Blame) -> Vec<(String, &str)> {
        let id = |l: &BlameLine| blame.commits[l.commit].id;
        blame.lines.iter().map(|l| (if id(l).is_null() { "-".into() } else { blame.commits[l.commit].summary.clone() }, l.text.as_str())).collect()
    }

    #[test]
    fn blame_of_the_working_copy() {
        let (_tmp, dir) = temp_repo();
        let dir = dir.as_path();
        let kept = "fn a() {}\nfn b() {}\nfn c() {}\n";
        std::fs::write(dir.join("a.rs"), format!("fn one() {{}}\nfn two() {{}}\n{kept}")).unwrap();
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-q", "-m", "first"]);
        // A changed line and a new one, not committed; then staged.
        std::fs::write(dir.join("a.rs"), format!("fn one() {{}}\nfn TWO() {{}}\nfn three() {{}}\n{kept}")).unwrap();
        let s = |text: &str| text.to_string();
        let mut want = vec![(s("first"), "fn one() {}"), (s("-"), "fn TWO() {}"), (s("-"), "fn three() {}")];
        want.extend(kept.lines().map(|line| (s("first"), line)));
        assert_eq!(blamed(&blame(dir, None, "a.rs").unwrap()), want);
        git(dir, &["add", "a.rs"]);
        let staged = blame(dir, None, "a.rs").unwrap();
        assert_eq!(blamed(&staged), want);
        assert!(staged.lang.is_some(), "highlighted");
        // Renamed and staged: still from the commit before.
        git(dir, &["mv", "a.rs", "b.rs"]);
        assert_eq!(blamed(&blame(dir, None, "b.rs").unwrap()), want);
        // Not known to git: git blame fails, and every line is new.
        std::fs::write(dir.join("new.txt"), "x\n\ty\n").unwrap();
        assert!(blame(dir, None, "new.txt").is_err());
        let new = blame_untracked(dir, "new.txt").unwrap();
        assert_eq!(blamed(&new), vec![(s("-"), "x"), (s("-"), "\ty")]);
        assert_eq!(new.max_chars, 5);
        assert!(blame_untracked(dir, "gone.txt").is_err());
    }
}
