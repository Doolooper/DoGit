//! Reading a repository with gitoxide (`gix`).
//!
//! This module knows nothing about the UI. It turns a repository into plain
//! data (`RepoData`) that any front end (egui today, maybe GPUI later) can show.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use gix::ObjectId;
use gix::bstr::ByteSlice;

/// Everything the UI needs to show one repository.
pub struct RepoData {
    /// Handle for later reads (diffs) from any thread.
    pub handle: gix::ThreadSafeRepository,
    /// The working tree (or the `.git` folder for a bare repository).
    pub path: PathBuf,
    /// Short name of the checked-out branch, or `None` when HEAD is detached.
    pub head_branch: Option<String>,
    pub head_id: Option<ObjectId>,
    pub local_branches: Vec<RefInfo>,
    /// Configured remote names, e.g. `origin`.
    pub remotes: Vec<String>,
    /// Each remote's default branch, e.g. `origin/main`: what `<remote>/HEAD` points at,
    /// else `<remote>/main`, else `<remote>/master`, when that exists.
    pub default_remote_branches: Vec<String>,
    pub remote_branches: Vec<RefInfo>,
    pub tags: Vec<RefInfo>,
    /// Commits newest first, children always before their parents.
    pub commits: Vec<CommitInfo>,
    /// Labels (branch and tag names) to show next to a commit.
    pub labels: HashMap<ObjectId, Vec<RefLabel>>,
    /// Row index in `commits` for every commit id.
    pub index_of: HashMap<ObjectId, usize>,
}

pub struct RefInfo {
    /// Short name, e.g. `main`, `origin/main`, `v1.0`.
    pub name: String,
    /// The commit the reference points at, after peeling tags.
    pub target: Option<ObjectId>,
    /// Author time of the target commit, seconds since the Unix epoch, when it is in the loaded history.
    pub time: Option<i64>,
    /// Local branches only: the remote-tracking branch it follows, e.g. `origin/feature/x`.
    pub upstream: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefKind {
    Head,
    Local,
    Remote,
    Tag,
}

#[derive(Clone)]
pub struct RefLabel {
    pub name: String,
    pub kind: RefKind,
}

/// What the history list shows of a commit. The full message and the author's
/// email are read when a commit is selected (`commit_text`), to save memory.
pub struct CommitInfo {
    pub id: ObjectId,
    pub parents: Vec<ObjectId>,
    pub summary: String,
    pub author_name: String,
    /// Author time, seconds since the Unix epoch.
    pub time_seconds: i64,
    /// Author's UTC offset in seconds.
    pub time_offset: i32,
}

/// The parts of a commit read only when it is selected.
pub struct CommitText {
    pub message: String,
    pub author_email: String,
}

/// Read the full message and author email of one commit.
pub fn commit_text(repo: &gix::Repository, id: ObjectId) -> Result<CommitText> {
    let commit = repo.find_commit(id)?;
    let message = commit.message_raw_sloppy().to_str_lossy().into_owned();
    let author_email = commit.author().map(|a| a.email.to_str_lossy().into_owned()).unwrap_or_default();
    Ok(CommitText { message, author_email })
}

/// Open the repository at or above `path` and read its refs and full history.
pub fn load(path: &Path) -> Result<RepoData> {
    let repo = gix::discover(path).with_context(|| format!("no Git repository at {}", path.display()))?;
    let repo_path = repo.workdir().unwrap_or_else(|| repo.git_dir()).to_path_buf();

    let head_branch = repo
        .head_name()
        .ok()
        .flatten()
        .map(|name| name.shorten().to_str_lossy().into_owned());
    let head_id = repo.head_id().ok().map(|id| id.detach());

    let platform = repo.references()?;
    let mut local_branches = collect_refs(platform.local_branches()?);
    for r in &mut local_branches {
        r.upstream = upstream_of(&repo, &r.name);
    }
    let remote_branches = collect_refs(platform.remote_branches()?)
        .into_iter()
        .filter(|r| !r.name.ends_with("/HEAD"))
        .collect::<Vec<_>>();
    let tags = collect_refs(platform.tags()?);
    let mut remotes: Vec<String> = repo.remote_names().iter().map(|n| n.to_str_lossy().into_owned()).collect();
    // Longest first, so `origin/x` is not taken for remote `origin` when `origin/x` is also a remote.
    remotes.sort_by_key(|r| std::cmp::Reverse(r.len()));
    let default_remote_branches = default_branches(&repo, &remotes, &remote_branches);

    let mut labels: HashMap<ObjectId, Vec<RefLabel>> = HashMap::new();
    if let (Some(id), None) = (head_id, &head_branch) {
        labels.entry(id).or_default().push(RefLabel { name: "HEAD".into(), kind: RefKind::Head });
    }
    for (list, kind) in [(&local_branches, RefKind::Local), (&remote_branches, RefKind::Remote), (&tags, RefKind::Tag)] {
        for r in list {
            if let Some(target) = r.target {
                labels.entry(target).or_default().push(RefLabel { name: r.name.clone(), kind });
            }
        }
    }

    // Walk from every branch, tag and HEAD so the whole graph is visible.
    let mut tips: Vec<ObjectId> = local_branches
        .iter()
        .chain(&remote_branches)
        .chain(&tags)
        .filter_map(|r| r.target)
        .chain(head_id)
        .collect();
    tips.sort();
    tips.dedup();

    // Ids and parents come from the commit-graph file when there is one, which
    // is fast; summaries and authors need each commit object, read on all cores.
    let handle = repo.clone().into_sync();
    let mut commits: Vec<CommitInfo> = Vec::new();
    if !tips.is_empty() {
        let walk = repo
            .rev_walk(tips)
            .sorting(gix::revision::walk::Sorting::DateOrder)
            .all()?;
        for info in walk {
            let info = info?;
            commits.push(CommitInfo {
                id: info.id,
                parents: info.parent_ids.iter().copied().collect(),
                summary: String::new(),
                author_name: String::new(),
                time_seconds: 0,
                time_offset: 0,
            });
        }
    }
    read_summaries(&handle, &mut commits)?;

    let index_of: HashMap<ObjectId, usize> = commits.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
    let mut remote_branches = remote_branches;
    let mut tags = tags;
    for r in local_branches.iter_mut().chain(&mut remote_branches).chain(&mut tags) {
        r.time = r.target.and_then(|t| index_of.get(&t)).map(|&i| commits[i].time_seconds);
    }

    Ok(RepoData {
        handle,
        path: repo_path,
        head_branch,
        head_id,
        local_branches,
        remotes,
        remote_branches,
        default_remote_branches,
        tags,
        commits,
        labels,
        index_of,
    })
}

/// Fill in summary, author name and author time of every commit, splitting the
/// list across threads.
fn read_summaries(handle: &gix::ThreadSafeRepository, commits: &mut [CommitInfo]) -> Result<()> {
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(16);
    let chunk = commits.len().div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        let workers: Vec<_> = commits
            .chunks_mut(chunk)
            .map(|part| {
                scope.spawn(move || -> Result<()> {
                    use gix::objs::FindExt;
                    let repo = handle.to_thread_local();
                    let mut buf = Vec::new();
                    for c in part {
                        let commit = repo.objects.find_commit(&c.id, &mut buf)?;
                        c.summary = commit.message_summary().to_str_lossy().into_owned();
                        let author = commit.author()?;
                        c.author_name = author.name.to_str_lossy().into_owned();
                        let time = author.time().unwrap_or_default();
                        c.time_seconds = time.seconds;
                        c.time_offset = time.offset;
                    }
                    Ok(())
                })
            })
            .collect();
        workers.into_iter().try_for_each(|w| w.join().expect("summary thread panicked"))
    })
}

/// The remote-tracking branch a local branch follows (`branch.<name>.remote` and `.merge`), short form.
fn upstream_of(repo: &gix::Repository, branch: &str) -> Option<String> {
    let full: gix::refs::FullName = format!("refs/heads/{branch}").try_into().ok()?;
    let tracking = repo.branch_remote_tracking_ref_name(full.as_ref(), gix::remote::Direction::Fetch)?.ok()?;
    Some(tracking.as_ref().shorten().to_str_lossy().into_owned())
}

fn default_branches(repo: &gix::Repository, remotes: &[String], remote_branches: &[RefInfo]) -> Vec<String> {
    let exists = |name: &str| remote_branches.iter().any(|r| r.name == name);
    remotes
        .iter()
        .filter_map(|remote| {
            let from_head = repo
                .find_reference(format!("refs/remotes/{remote}/HEAD").as_str())
                .ok()
                .and_then(|r| match r.target() {
                    gix::refs::TargetRef::Symbolic(name) => Some(name.shorten().to_str_lossy().into_owned()),
                    gix::refs::TargetRef::Object(_) => None,
                });
            from_head
                .filter(|name| exists(name))
                .or_else(|| [format!("{remote}/main"), format!("{remote}/master")].into_iter().find(|n| exists(n)))
        })
        .collect()
}

fn collect_refs(iter: gix::reference::iter::Iter<'_, '_>) -> Vec<RefInfo> {
    let mut refs: Vec<RefInfo> = iter
        .filter_map(Result::ok)
        .map(|mut r| {
            let name = r.name().shorten().to_str_lossy().into_owned();
            let target = r.peel_to_id().ok().map(|id| id.detach());
            RefInfo { name, target, time: None, upstream: None }
        })
        .collect();
    refs.sort_by_key(|r| r.name.to_lowercase());
    refs
}

/// A commit message without its summary line: the lines after the first,
/// minus the blank lines that separate them, trimmed at the end.
pub fn message_body(message: &str) -> &str {
    match message.split_once('\n') {
        Some((_, rest)) => rest.trim_start_matches(['\n', '\r']).trim_end(),
        None => "",
    }
}

/// Format a Git time as `YYYY-MM-DD HH:MM` in the author's own time zone.
pub fn format_time(seconds: i64, offset: i32) -> String {
    let local = seconds + i64::from(offset);
    let days = local.div_euclid(86_400);
    let secs_of_day = local.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", secs_of_day / 3600, (secs_of_day % 3600) / 60)
}

/// Days since 1970-01-01 to a (year, month, day) date. Howard Hinnant's algorithm.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::{format_time, message_body};

    #[test]
    fn message_body_drops_the_summary() {
        assert_eq!(message_body("Summary only"), "");
        assert_eq!(message_body("Summary only\n"), "");
        assert_eq!(message_body("Summary\n\nBody line 1\nBody line 2\n\n"), "Body line 1\nBody line 2");
        assert_eq!(message_body("Summary\r\n\r\nBody\r\n"), "Body");
    }

    /// Load a real repository and report timings:
    /// `$env:DOGIT_TEST_REPO = "D:\some\repo"; cargo test --release load_real_repo -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn load_real_repo() {
        let path = std::env::var("DOGIT_TEST_REPO").expect("set DOGIT_TEST_REPO");
        let start = std::time::Instant::now();
        let repo = super::load(std::path::Path::new(&path)).unwrap();
        let loaded = start.elapsed();
        let rows = crate::graph::layout(&repo.commits);
        let max_lanes = rows.max_width();
        println!(
            "{}: {} commits, {} branches, {} remotes, {} tags, head {:?}; load {:?}, graph {:?}, max lanes {}",
            repo.path.display(),
            repo.commits.len(),
            repo.local_branches.len(),
            repo.remote_branches.len(),
            repo.tags.len(),
            repo.head_branch,
            loaded,
            start.elapsed() - loaded,
            max_lanes
        );
        // Rough heap use of the loaded data, to see where memory goes.
        let mb = |bytes: usize| bytes as f64 / 1_048_576.0;
        let text: usize = repo
            .commits
            .iter()
            .map(|c| c.summary.capacity() + c.author_name.capacity())
            .sum();
        let parents: usize = repo.commits.iter().map(|c| c.parents.capacity() * 20).sum();
        println!(
            "  memory: commit structs {:.0} MB, text {:.0} MB, parents {:.0} MB, index_of ~{:.0} MB, graph {:.1} MB",
            mb(repo.commits.capacity() * std::mem::size_of::<super::CommitInfo>()),
            mb(text),
            mb(parents),
            mb(repo.index_of.capacity() * 32),
            mb(rows.heap_bytes()),
        );
        for c in repo.commits.iter().take(3) {
            println!("  {} {} | {} | {}", c.id.to_hex_with_len(8), format_time(c.time_seconds, c.time_offset), c.author_name, c.summary);
        }
        assert!(!repo.commits.is_empty());

        // Diff the newest commits and report the slowest one.
        let handle = repo.handle.to_thread_local();
        let mut slowest = (std::time::Duration::ZERO, String::new());
        for c in repo.commits.iter().take(50) {
            let start = std::time::Instant::now();
            let files = crate::diff::commit_changes(&handle, c.id).unwrap();
            let mut lines = 0;
            for f in &files {
                lines += crate::diff::file_diff(&handle, f).unwrap().lines.len();
            }
            let took = start.elapsed();
            if took > slowest.0 {
                slowest = (took, format!("{} ({} files, {} diff lines)", c.id.to_hex_with_len(8), files.len(), lines));
            }
        }
        println!("  slowest full diff of the newest 50 commits: {:?} for {}", slowest.0, slowest.1);
    }

    #[test]
    fn reads_upstreams_and_default_branches() {
        use crate::worktree::tests_support::{git, temp_repo};
        let (_tmp, repo) = temp_repo();
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "one"]);
        git(&repo, &["branch", "feature/x"]);
        git(&repo, &["remote", "add", "origin", "https://example.invalid/r.git"]);
        for name in ["main", "feature/x", "develop"] {
            git(&repo, &["update-ref", &format!("refs/remotes/origin/{name}"), "HEAD"]);
        }
        git(&repo, &["config", "branch.feature/x.remote", "origin"]);
        git(&repo, &["config", "branch.feature/x.merge", "refs/heads/feature/x"]);
        git(&repo, &["symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/develop"]);

        let data = super::load(&repo).unwrap();
        let upstream = |name: &str| data.local_branches.iter().find(|r| r.name == name).unwrap().upstream.clone();
        assert_eq!(upstream("feature/x").as_deref(), Some("origin/feature/x"));
        assert_eq!(upstream("main"), None);
        assert_eq!(data.default_remote_branches, ["origin/develop"]);

        // Without origin/HEAD, main is the default.
        git(&repo, &["update-ref", "-d", "--no-deref", "refs/remotes/origin/HEAD"]);
        assert_eq!(super::load(&repo).unwrap().default_remote_branches, ["origin/main"]);
    }

    #[test]
    fn formats_utc_and_offset() {
        assert_eq!(format_time(0, 0), "1970-01-01 00:00");
        // 2024-02-29 12:34 UTC, shown at +02:00.
        assert_eq!(format_time(1_709_210_040, 7200), "2024-02-29 14:34");
    }
}
