//! Commits that add or remove a text in their changes, as `git log -S`
//! finds them, but on all cores and with `gix`: a file pair counts when
//! the text is in it a different number of times before and after.
//! Ignoring case unless asked, as the rest of the search does. UI-free.
//!
//! As git: merges are left out, binary files are looked in too, and a
//! renamed file is compared with what it was renamed from, so moving a
//! file does not count. Files over 20 MB are not read.

use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use gix::ObjectId;
use gix::bstr::ByteSlice;
use gix::object::tree::diff::ChangeDetached;

use crate::diff::MAX_DIFF_BYTES;
use crate::git::{self, RepoData};
use crate::stop::Stop;

/// How many commits a thread takes at a time: few enough that the newest
/// come first, enough that taking them costs nothing.
const BATCH: usize = 64;

/// `part` is told at most this often.
const PART_EVERY: Duration = Duration::from_millis(100);

/// Of `rows` (indices into `repo.commits`, ascending), those whose changes
/// add or remove `text`, ascending. `part` hears, now and then, what was
/// found so far and how many rows were looked at. Once `stop` is set the
/// answer is any.
pub fn find(repo: &RepoData, rows: &[usize], text: &str, case: bool, stop: &Stop, part: &(dyn Fn(&[usize], usize) + Sync)) -> Vec<usize> {
    let needle = if case { text.as_bytes().to_vec() } else { text.to_lowercase().into_bytes() };
    if needle.is_empty() {
        return rows.to_vec();
    }
    let (next, looked) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let found = Mutex::new(Vec::new());
    let told = Mutex::new(Instant::now());
    let work = || {
        let thread_repo = repo.handle.to_thread_local();
        loop {
            let start = next.fetch_add(BATCH, Ordering::Relaxed);
            if start >= rows.len() || stop.is_set() {
                return;
            }
            let batch = &rows[start..(start + BATCH).min(rows.len())];
            let hits: Vec<usize> = batch.iter().copied().filter(|&i| !stop.is_set() && changes_text(&thread_repo, &repo.commits[i].parents, repo.commits[i].id, &needle, case)).collect();
            let looked = looked.fetch_add(batch.len(), Ordering::Relaxed) + batch.len();
            let mut found = found.lock().expect("pickaxe results");
            found.extend(hits);
            found.sort_unstable();
            let mut told = told.lock().expect("pickaxe time");
            if told.elapsed() >= PART_EVERY {
                *told = Instant::now();
                part(&found, looked);
            }
        }
    };
    std::thread::scope(|scope| {
        for _ in 0..git::threads() {
            scope.spawn(work);
        }
    });
    found.into_inner().expect("pickaxe results")
}

/// Whether `commit` adds or removes `needle` (lower case unless `case`).
fn changes_text(repo: &gix::Repository, parents: &[ObjectId], commit: ObjectId, needle: &[u8], case: bool) -> bool {
    if parents.len() > 1 {
        return false;
    }
    let tree = |id: ObjectId| repo.find_commit(id).ok().and_then(|commit| commit.tree().ok());
    let Some(new) = tree(commit) else { return false };
    let old = match parents.first() {
        Some(&parent) => match tree(parent) {
            Some(old) => Some(old),
            None => return false,
        },
        None => None,
    };
    // Without renames first, which is quick; they matter only when a file
    // that has the text came and another went.
    let plain = gix::diff::Options::default().with_rewrites(None);
    let Ok(changes) = repo.diff_tree_to_tree(old.as_ref(), Some(&new), Some(plain)) else { return false };
    let count = |id: ObjectId| count_in(repo, id, needle, case);
    let mut came_or_went = false;
    for change in &changes {
        match change {
            ChangeDetached::Modification { entry_mode, previous_id, id, .. } if entry_mode.is_blob() => {
                if count(*previous_id) != count(*id) {
                    return true;
                }
            }
            ChangeDetached::Addition { entry_mode, id, .. } | ChangeDetached::Deletion { entry_mode, id, .. } if entry_mode.is_blob() => {
                came_or_went |= count(*id) > 0;
            }
            _ => {}
        }
    }
    if !came_or_went {
        return false;
    }
    let Ok(changes) = repo.diff_tree_to_tree(old.as_ref(), Some(&new), None) else { return false };
    changes.iter().any(|change| match change {
        ChangeDetached::Modification { entry_mode, previous_id, id, .. } if entry_mode.is_blob() => count(*previous_id) != count(*id),
        ChangeDetached::Rewrite { entry_mode, source_id, id, copy: false, .. } if entry_mode.is_blob() => count(*source_id) != count(*id),
        ChangeDetached::Rewrite { entry_mode, id, copy: true, .. } if entry_mode.is_blob() => count(*id) > 0,
        ChangeDetached::Addition { entry_mode, id, .. } | ChangeDetached::Deletion { entry_mode, id, .. } if entry_mode.is_blob() => count(*id) > 0,
        _ => false,
    })
}

/// How many times the blob has `needle`, ignoring ASCII case unless
/// `case`; 0 for a very large one.
fn count_in(repo: &gix::Repository, id: ObjectId, needle: &[u8], case: bool) -> usize {
    let Ok(header) = repo.find_header(id) else { return 0 };
    if header.size() > MAX_DIFF_BYTES as u64 {
        return 0;
    }
    let Ok(blob) = repo.find_blob(id) else { return 0 };
    if case { blob.data.find_iter(needle).count() } else { count(&blob.data, needle) }
}

/// Non-overlapping times `data` has `needle` (lower case), ignoring ASCII case.
fn count(data: &[u8], needle: &[u8]) -> usize {
    if needle.iter().any(u8::is_ascii_alphabetic) {
        data.to_ascii_lowercase().find_iter(needle).count()
    } else {
        data.find_iter(needle).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::tests_support::{git, temp_repo};

    #[test]
    fn counts_ignoring_case() {
        assert_eq!(count(b"Foo foo FOO fo", b"foo"), 3);
        assert_eq!(count(b"aaaa", b"aa"), 2, "not overlapping");
        assert_eq!(count(b"x = 1;", b"= 1"), 1);
        assert_eq!(count(b"", b"x"), 0);
    }

    /// The same commits as `git log -i -S`, in a history with an edit, a
    /// move, a merge, a copy, a deleted file and a binary file.
    #[test]
    fn finds_what_git_log_s_finds() {
        let (_tmp, repo) = temp_repo();
        let write = |file: &str, text: &[u8]| {
            std::fs::create_dir_all(repo.join(file).parent().unwrap()).unwrap();
            std::fs::write(repo.join(file), text).unwrap();
        };
        let commit = |message: &str| {
            git(&repo, &["add", "-A"]);
            git(&repo, &["commit", "-q", "--allow-empty", "-m", message]);
        };
        let body = |extra: &str| format!("{}{extra}", (0..30).map(|i| format!("line {i}\n")).collect::<String>());
        write("a.txt", body("").as_bytes());
        commit("start");
        write("a.txt", body("call Needle()\n").as_bytes());
        commit("add needle");
        write("a.txt", body("call needle()\nother\n").as_bytes());
        commit("touch the line, same count");
        std::fs::create_dir_all(repo.join("src")).unwrap();
        git(&repo, &["mv", "a.txt", "src/b.txt"]);
        commit("move it");
        git(&repo, &["checkout", "-q", "-b", "side"]);
        write("side.txt", b"NEEDLE on the side\n");
        commit("needle on a side branch");
        git(&repo, &["checkout", "-q", "main"]);
        write("bin.dat", b"needle\0binary");
        commit("binary needle");
        git(&repo, &["merge", "-q", "--no-ff", "-m", "merge side", "side"]);
        write("src/b.txt", body("").as_bytes());
        commit("remove needle");
        std::fs::remove_file(repo.join("side.txt")).unwrap();
        commit("delete side");
        let data = crate::git::load(&repo).unwrap();
        let rows: Vec<usize> = (0..data.commits.len()).collect();
        let ours: Vec<String> = find(&data, &rows, "needle", false, &Stop::default(), &|_, _| {}).into_iter().map(|i| data.commits[i].summary.clone()).collect();
        let theirs: Vec<String> = git(&repo, &["log", "--all", "-i", "-S", "needle", "--format=%s"]).lines().map(String::from).collect();
        let sorted = |mut list: Vec<String>| {
            list.sort();
            list
        };
        assert_eq!(sorted(ours.clone()), sorted(theirs), "{ours:?}");
        assert!(ours.contains(&"add needle".to_string()) && !ours.contains(&"move it".to_string()) && ours.contains(&"binary needle".to_string()));
        // In the case typed, as git log -S without -i.
        let ours: Vec<String> = find(&data, &rows, "Needle", true, &Stop::default(), &|_, _| {}).into_iter().map(|i| data.commits[i].summary.clone()).collect();
        let theirs: Vec<String> = git(&repo, &["log", "--all", "-S", "Needle", "--format=%s"]).lines().map(String::from).collect();
        assert_eq!(sorted(ours.clone()), sorted(theirs), "{ours:?}");
        assert!(ours.contains(&"touch the line, same count".to_string()), "Needle became needle");
        // Only the rows asked about.
        let first = find(&data, &rows[..2], "needle", false, &Stop::default(), &|_, _| {});
        assert!(first.iter().all(|&i| i < 2));
        // Nothing is looked at once nobody waits.
        let stop = Stop::default();
        stop.set();
        assert!(find(&data, &rows, "needle", false, &stop, &|_, _| {}).is_empty());
    }

    /// `DOGIT_TEST_REPO` and `DOGIT_TEST_TEXT`: how long until the first
    /// match and all of them, against `git log -i -S` from HEAD.
    #[test]
    #[ignore]
    fn pickaxe_real_repo() {
        let path = std::env::var("DOGIT_TEST_REPO").expect("set DOGIT_TEST_REPO");
        let text = std::env::var("DOGIT_TEST_TEXT").expect("set DOGIT_TEST_TEXT");
        let repo = crate::git::load(std::path::Path::new(&path)).unwrap();
        // HEAD's history only, as git log HEAD walks it.
        let head: std::collections::HashSet<ObjectId> = git(std::path::Path::new(&path), &["rev-list", "HEAD"]).lines().map(|l| ObjectId::from_hex(l.as_bytes()).unwrap()).collect();
        let rows: Vec<usize> = (0..repo.commits.len()).filter(|&i| head.contains(&repo.commits[i].id)).collect();
        let start = std::time::Instant::now();
        let first = Mutex::new(None);
        let found = find(&repo, &rows, &text, false, &Stop::default(), &|found, _| {
            let mut first = first.lock().unwrap();
            if first.is_none() && !found.is_empty() {
                *first = Some(start.elapsed());
            }
        });
        println!("{} commits of HEAD: {} found, first after {:?}, all in {:?}", rows.len(), found.len(), first.lock().unwrap(), start.elapsed());
        if let Ok(out) = std::env::var("DOGIT_TEST_OUT") {
            std::fs::write(out, found.iter().map(|&i| format!("{}\n", repo.commits[i].id)).collect::<String>()).unwrap();
        }
    }
}
