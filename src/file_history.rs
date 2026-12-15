//! One file's history (`git log --follow`, across renames) and its blame
//! (`git blame --porcelain`). Both through the `git` CLI: gix's blame would
//! add its size to the binary, and git's rename following is what users
//! know. UI-free; `app.rs` and `blame_view.rs` draw them.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result};
use gix::ObjectId;

use crate::highlight::{self, Language, State};
use crate::worktree::run_git;

/// The commits that changed a file, newest first, each with the file's path
/// in that commit (it differs before a rename).
pub fn log(repo: &Path, from: ObjectId, path: &str) -> Result<Vec<(ObjectId, String)>> {
    let from = from.to_string();
    let out = run_git(
        repo,
        &["-c", "core.quotePath=false", "log", "--follow", "--format=%x01%H", "--name-status", &from, "--", path],
        None,
    )?;
    Ok(parse_log(&out, path))
}

/// Parse `git log --format=%x01%H --name-status` output. A commit without a
/// status line (a merge) keeps the path of the commit after it.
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
    /// The file's language, when it is highlighted.
    pub lang: Option<&'static Language>,
}

/// Blame `path` as it is in commit `at`.
pub fn blame(repo: &Path, at: ObjectId, path: &str) -> Result<Blame> {
    let at = at.to_string();
    let out = run_git(repo, &["blame", "--porcelain", &at, "--", path], None).context("git blame failed")?;
    let mut blame = parse_blame(&out);
    if let Some(lang) = highlight::language(path) {
        let states = highlight::line_states(lang, blame.lines.iter().map(|l| l.text.as_str()));
        for (line, state) in blame.lines.iter_mut().zip(states) {
            line.state = state;
        }
        blame.lang = Some(lang);
    }
    Ok(blame)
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
                let text = text.replace('\t', "    ");
                blame.max_chars = blame.max_chars.max(text.chars().count());
                blame.lines.push(BlameLine { commit, text, state: State::Code });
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
        assert_eq!(lines, vec![(0, "one"), (0, "two    Tab"), (1, "three")]);
        assert_eq!(blame.max_chars, 10);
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

        let blame = blame(dir, edit, "new.txt").unwrap();
        let by: Vec<(&str, &str)> =
            blame.lines.iter().map(|l| (blame.commits[l.commit].summary.as_str(), l.text.as_str())).collect();
        assert_eq!(by, vec![("first", "one"), ("edit", "TWO"), ("first", "three"), ("first", "four"), ("first", "five")]);
        assert_eq!(blame.commits.iter().find(|c| c.id == first).unwrap().author, "DoGit Test");
    }
}
