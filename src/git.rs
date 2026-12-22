//! Reading a repository with gitoxide (`gix`).
//!
//! This module knows nothing about the UI. It turns a repository into plain
//! data (`RepoData`) for the views to show.

use std::borrow::Cow;
use std::collections::{BinaryHeap, HashMap, HashSet};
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
    /// The bisect in progress, if one is.
    pub bisect: Option<crate::bisecting::State>,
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
    /// A commit marked in a bisect: the name says how.
    Bisect,
}

#[derive(Clone)]
pub struct RefLabel {
    pub name: String,
    pub kind: RefKind,
}

/// What the history list shows of a commit. The full message and the author's
/// email are read when a commit is selected (`commit_text`), to save memory.
#[derive(Clone)]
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

impl RepoData {
    /// Whether a remote branch, as last fetched or pushed, has commit `at` (a row of `commits`).
    pub fn is_pushed(&self, at: usize) -> bool {
        // Children come before their parents, so only the rows above it can lead to it.
        let mut next: Vec<usize> = self.remote_branches.iter().filter_map(|branch| self.index_of.get(&branch.target?).copied()).filter(|&i| i <= at).collect();
        let mut seen = vec![false; at + 1];
        while let Some(i) = next.pop() {
            if i == at {
                return true;
            }
            if !std::mem::replace(&mut seen[i], true) {
                next.extend(self.commits[i].parents.iter().filter_map(|id| self.index_of.get(id).copied()).filter(|&i| i <= at));
            }
        }
        false
    }
}

/// Reads the messages of many commits, one after the other.
pub struct Messages {
    repo: gix::Repository,
    buf: Vec<u8>,
}

impl Messages {
    pub fn new(handle: &gix::ThreadSafeRepository) -> Self {
        Self { repo: handle.to_thread_local(), buf: Vec::new() }
    }

    /// The whole message, if the commit can be read.
    pub fn read(&mut self, id: ObjectId) -> Option<Cow<'_, str>> {
        use gix::objs::FindExt;
        self.repo.objects.find_commit(&id, &mut self.buf).ok().map(|commit| commit.message.to_str_lossy())
    }

    /// The author's email, if the commit can be read.
    pub fn author_email(&mut self, id: ObjectId) -> Option<String> {
        use gix::objs::FindExt;
        let commit = self.repo.objects.find_commit(&id, &mut self.buf).ok()?;
        commit.author().ok().map(|author| author.email.to_str_lossy().into_owned())
    }
}

/// Every file in the tree of `commit`, with `/` between folders. For the
/// suggestions of `path:` in the search.
pub fn tree_files(handle: &gix::ThreadSafeRepository, commit: ObjectId) -> Result<Vec<String>> {
    let repo = handle.to_thread_local();
    let tree = repo.find_commit(commit)?.tree()?;
    let mut recorder = gix::traverse::tree::Recorder::default();
    tree.traverse().breadthfirst(&mut recorder)?;
    Ok(recorder.records.into_iter().filter(|entry| !entry.mode.is_tree()).map(|entry| entry.filepath.to_str_lossy().into_owned()).collect())
}

/// How many threads read commits.
pub fn threads() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get()).min(16)
}

/// Open the repository at or above `path` and read its refs and full history.
pub fn load(path: &Path) -> Result<RepoData> {
    load_from(path, None)
}

/// Read the repository of `prev` again, reusing its commits: only commits that
/// are new since then are read, and commits no branch, tag or HEAD reaches any
/// more are dropped. Falls back to a full load when there are very many new commits.
pub fn reload(prev: &RepoData) -> Result<RepoData> {
    load_from(&prev.path, Some(prev))
}

/// More new commits than this and a full load is quicker than adding them one by one.
const MAX_NEW_COMMITS: usize = 20_000;

fn load_from(path: &Path, prev: Option<&RepoData>) -> Result<RepoData> {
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

    let bisect = crate::bisecting::read(&repo);
    for (id, mark) in bisect.iter().flat_map(|state| state.marks()) {
        labels.entry(id).or_default().push(RefLabel { name: format!("bisect: {}", mark.word()), kind: RefKind::Bisect });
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

    let handle = repo.clone().into_sync();
    let incremental = match prev {
        Some(prev) => incremental_commits(&repo, &tips, prev)?,
        None => None,
    };
    let commits = match incremental {
        Some(commits) => commits,
        None => full_history(&repo, &handle, tips)?,
    };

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
        bisect,
    })
}

/// Every commit reachable from `tips`, newest first and children before parents.
/// Ids and parents come from the commit-graph file when there is one, which is
/// fast; summaries and authors need each commit object, read on all cores.
fn full_history(repo: &gix::Repository, handle: &gix::ThreadSafeRepository, tips: Vec<ObjectId>) -> Result<Vec<CommitInfo>> {
    let mut commits = Vec::new();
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
    read_summaries(handle, &mut commits)?;
    Ok(commits)
}

/// The history for `tips`, built from `prev`'s commits plus the new ones, in the
/// order a full load gives as far as dates allow. `None` when a full load is better.
fn incremental_commits(repo: &gix::Repository, tips: &[ObjectId], prev: &RepoData) -> Result<Option<Vec<CommitInfo>>> {
    use gix::objs::FindExt;
    let old = &prev.commits;

    // New commits: everything reachable from the tips, stopping at loaded commits.
    let mut new: Vec<CommitInfo> = Vec::new();
    let mut seen: HashSet<ObjectId> = HashSet::new();
    let mut stack: Vec<ObjectId> = tips.iter().copied().filter(|t| !prev.index_of.contains_key(t)).collect();
    let mut buf = Vec::new();
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        if new.len() >= MAX_NEW_COMMITS {
            return Ok(None);
        }
        // Not a commit, or missing (a shallow clone's boundary): left out, as the full walk does.
        let Ok(commit) = repo.objects.find_commit(&id, &mut buf) else {
            continue;
        };
        let parents: Vec<ObjectId> = commit.parents().collect();
        stack.extend(parents.iter().filter(|p| !prev.index_of.contains_key(*p) && !seen.contains(*p)));
        let mut info = CommitInfo {
            id,
            parents,
            summary: String::new(),
            author_name: String::new(),
            time_seconds: 0,
            time_offset: 0,
        };
        fill_summary(&mut info, &commit)?;
        new.push(info);
    }
    let new = sort_newest_first(new);

    // Old commits stay when a tip or a new commit still reaches them. Rows are in
    // child-before-parent order, so one pass from the top marks all of them.
    let mut keep = vec![false; old.len()];
    for id in tips.iter().chain(new.iter().flat_map(|c| &c.parents)) {
        if let Some(&row) = prev.index_of.get(id) {
            keep[row] = true;
        }
    }
    for row in 0..old.len() {
        if keep[row] {
            for p in &old[row].parents {
                if let Some(&parent) = prev.index_of.get(p) {
                    keep[parent] = true;
                }
            }
        }
    }

    // Merge both lists by date. An old commit never has a new one as parent, so a
    // new commit may always go first; it must go before the old commits it builds on.
    let mut last_child: HashMap<usize, usize> = HashMap::new();
    for (i, c) in new.iter().enumerate() {
        for p in &c.parents {
            if let Some(&row) = prev.index_of.get(p) {
                last_child.insert(row, i);
            }
        }
    }
    let mut commits = Vec::with_capacity(new.len() + old.len());
    let mut new = new.into_iter().enumerate().peekable();
    for (row, commit) in old.iter().enumerate().filter(|(row, _)| keep[*row]) {
        let must = last_child.get(&row).copied();
        while let Some((_, c)) = new.next_if(|(i, c)| must.is_some_and(|m| *i <= m) || c.time_seconds > commit.time_seconds) {
            commits.push(c);
        }
        commits.push(commit.clone());
    }
    commits.extend(new.map(|(_, c)| c));
    Ok(Some(commits))
}

/// Order commits children before parents, newest first among those whose children are placed.
fn sort_newest_first(commits: Vec<CommitInfo>) -> Vec<CommitInfo> {
    let pos: HashMap<ObjectId, usize> = commits.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
    let mut children = vec![0u32; commits.len()];
    for c in &commits {
        for p in &c.parents {
            if let Some(&j) = pos.get(p) {
                children[j] += 1;
            }
        }
    }
    let mut ready: BinaryHeap<(i64, usize)> =
        (0..commits.len()).filter(|&i| children[i] == 0).map(|i| (commits[i].time_seconds, i)).collect();
    let mut order = Vec::with_capacity(commits.len());
    while let Some((_, i)) = ready.pop() {
        order.push(i);
        for p in &commits[i].parents {
            if let Some(&j) = pos.get(p) {
                children[j] -= 1;
                if children[j] == 0 {
                    ready.push((commits[j].time_seconds, j));
                }
            }
        }
    }
    let mut slots: Vec<Option<CommitInfo>> = commits.into_iter().map(Some).collect();
    order.into_iter().map(|i| slots[i].take().expect("each commit placed once")).collect()
}

/// Summary, author name and author time from a decoded commit.
fn fill_summary(c: &mut CommitInfo, commit: &gix::objs::CommitRef<'_>) -> Result<()> {
    c.summary = commit.message_summary().to_str_lossy().into_owned();
    let author = commit.author()?;
    c.author_name = author.name.to_str_lossy().into_owned();
    let time = author.time().unwrap_or_default();
    c.time_seconds = time.seconds;
    c.time_offset = time.offset;
    Ok(())
}

/// Fill in summary, author name and author time of every commit, splitting the
/// list across threads.
fn read_summaries(handle: &gix::ThreadSafeRepository, commits: &mut [CommitInfo]) -> Result<()> {
    let chunk = commits.len().div_ceil(threads()).max(1);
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
                        fill_summary(c, &commit)?;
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
pub fn civil_from_days(days: i64) -> (i64, u32, u32) {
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
    fn lists_the_files_of_a_tree() {
        use crate::worktree::tests_support::{git, temp_repo};
        let (_tmp, repo) = temp_repo();
        std::fs::create_dir_all(repo.join("src/deep")).unwrap();
        for file in ["a.txt", "src/b.rs", "src/deep/c.rs"] {
            std::fs::write(repo.join(file), "x").unwrap();
        }
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-q", "-m", "files"]);
        let data = super::load(&repo).unwrap();
        let mut files = super::tree_files(&data.handle, data.head_id.unwrap()).unwrap();
        files.sort();
        assert_eq!(files, ["a.txt", "src/b.rs", "src/deep/c.rs"]);
    }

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
        if let Some(head) = repo.head_id {
            let start = std::time::Instant::now();
            let line = crate::graph::first_parent_line(&repo.commits, &repo.index_of, head);
            let graph = crate::graph::layout_subset(&repo.commits, &line);
            println!("  current branch only: {} commits, {:?}, graph {:.1} MB", line.len(), start.elapsed(), graph.heap_bytes() as f64 / 1_048_576.0);
        }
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
        // The app diffs one file when it is selected: the slowest of those.
        let mut slowest_file = (std::time::Duration::ZERO, String::new());
        let mut slowest_count = (std::time::Duration::ZERO, String::new());
        let mut slowest_words = (std::time::Duration::ZERO, String::new());
        for c in repo.commits.iter().take(50) {
            let start = std::time::Instant::now();
            let files = crate::diff::commit_changes(&handle, c.id).unwrap();
            let one = std::time::Instant::now();
            std::hint::black_box(crate::diff::count_lines(&repo.handle, &files, &Default::default(), crate::diff::file_lines));
            if one.elapsed() > slowest_count.0 {
                slowest_count = (one.elapsed(), format!("{} files", files.len()));
            }
            let start = start + one.elapsed();
            let mut lines = 0;
            for f in &files {
                let one = std::time::Instant::now();
                let diff = crate::diff::file_diff(&handle, f, crate::diff::Options::default()).unwrap();
                lines += diff.lines.len();
                let words = std::time::Instant::now();
                std::hint::black_box(crate::words::changed(&diff.lines));
                if words.elapsed() > slowest_words.0 {
                    slowest_words = (words.elapsed(), format!("{} ({} lines, {} marked)", f.path, diff.lines.len(), diff.words.len()));
                }
                let one = one + words.elapsed();
                if one.elapsed() > slowest_file.0 {
                    slowest_file = (one.elapsed(), f.path.clone());
                }
            }
            let took = start.elapsed();
            if took > slowest.0 {
                slowest = (took, format!("{} ({} files, {} diff lines)", c.id.to_hex_with_len(8), files.len(), lines));
            }
        }
        println!("  slowest full diff of the newest 50 commits: {:?} for {}", slowest.0, slowest.1);
        println!("  slowest single file of those: {:?} for {}", slowest_file.0, slowest_file.1);
        println!("  slowest count of a commit's lines: {:?} for {}", slowest_count.0, slowest_count.1);
        println!("  slowest changed words of a file: {:?} for {}", slowest_words.0, slowest_words.1);

        let start = std::time::Instant::now();
        let again = super::reload(&repo).unwrap();
        let reloaded = start.elapsed();
        let graph = crate::graph::layout(&again.commits);
        println!("  reload with nothing new: {:?}, graph {:?}", reloaded, start.elapsed() - reloaded);
        assert_eq!(again.commits.len(), repo.commits.len());
        drop(graph);

        // Working-copy status: git status, then the operation in progress
        // and the merge tool (step 19).
        let start = std::time::Instant::now();
        let status = crate::worktree::status(&repo.path);
        println!("  status: {:?} ({} entries)", start.elapsed(), status.as_ref().map_or(0, |s| s.entries.len()));
        let entries: Vec<_> = status.iter().flat_map(|status| status.unstaged().map(|e| (e.clone(), false)).chain(status.staged().map(|e| (e.clone(), true)))).collect();
        let start = std::time::Instant::now();
        let counted = crate::worktree::count_lines(&repo.handle, &entries, &Default::default()).map_or(0, |lines| lines.iter().flatten().count());
        println!("  counting the lines of those: {:?} ({counted} counted)", start.elapsed());
        // The Stashes mode's list (step 18).
        let start = std::time::Instant::now();
        let stashes = crate::stash::list(&handle).map_or(0, |s| s.len());
        println!("  stash list: {:?} ({stashes} stashes)", start.elapsed());

        // One file's history, blame and highlighting (steps 20, 22), with
        // DOGIT_TEST_FILE set to a path in the repository.
        let Ok(file) = std::env::var("DOGIT_TEST_FILE") else {
            println!("  set DOGIT_TEST_FILE to a file in the repository for file history, blame and highlighting");
            return;
        };
        let head = repo.head_id.expect("HEAD");
        let start = std::time::Instant::now();
        let commits = crate::file_history::log(&repo.path, head, &file).unwrap();
        println!("  file history of {file}: {:?} ({} commits)", start.elapsed(), commits.len());
        let start = std::time::Instant::now();
        let blame = crate::file_history::blame(&repo.path, Some(head), &file).unwrap();
        println!("  blame with highlighting: {:?} ({} lines from {} commits)", start.elapsed(), blame.lines.len(), blame.commits.len());
        let start = std::time::Instant::now();
        let working = crate::file_history::blame(&repo.path, None, &file).unwrap();
        println!("  blame of the working copy: {:?} ({} lines)", start.elapsed(), working.lines.len());
        let text = crate::find::Text::Blame(std::sync::Arc::new(blame.clone()));
        let (plain, case, words) = (crate::find::Options::default(), crate::find::Options { case: true, words: false }, crate::find::Options { case: false, words: true });
        for (wanted, options, how) in [("e", plain, ""), ("return", plain, ""), ("nowhere at all", plain, ""), ("e", case, ", match case"), ("e", words, ", whole words")] {
            let start = std::time::Instant::now();
            let found = crate::find::Found::new(wanted, options, &text);
            println!("  finding {wanted:?}{how} in it: {:?} ({} matches)", start.elapsed(), found.len());
        }
        if let Some(lang) = blame.lang {
            let lines: Vec<&str> = blame.lines.iter().map(|l| l.text.as_str()).collect();
            let start = std::time::Instant::now();
            let states = crate::highlight::line_states(lang, &lines);
            let took = start.elapsed();
            let start = std::time::Instant::now();
            for (text, state) in lines.iter().zip(&states).take(60) {
                std::hint::black_box(crate::highlight::line(lang, text, *state));
            }
            println!("  highlighting: line states {took:?}, the 60 lines of a screen {:?}", start.elapsed());
        }
    }

    #[test]
    fn reload_matches_a_full_load() {
        use crate::worktree::tests_support::{git, temp_repo};
        let (_tmp, repo) = temp_repo();
        // Commit with fixed author and committer dates, so the order is known.
        let commit_at = |message: &str, time: u32, extra: &[&str]| {
            let date = format!("@{time} +0000");
            let out = std::process::Command::new("git")
                .current_dir(&repo)
                .env("GIT_AUTHOR_DATE", &date)
                .env("GIT_COMMITTER_DATE", &date)
                .args(["commit", "-q", "--allow-empty", "-m", message])
                .args(extra)
                .output()
                .unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        };
        let ids = |data: &super::RepoData| data.commits.iter().map(|c| (c.id, c.summary.clone(), c.time_seconds)).collect::<Vec<_>>();
        let check = |prev: &super::RepoData, what: &str| {
            let reloaded = super::reload(prev).unwrap();
            let full = super::load(&repo).unwrap();
            assert_eq!(ids(&reloaded), ids(&full), "after {what}");
            assert_eq!(reloaded.index_of, full.index_of, "after {what}");
            assert_eq!(reloaded.head_id, full.head_id, "after {what}");
            reloaded
        };

        commit_at("c1", 1_000, &[]);
        commit_at("c2", 2_000, &[]);
        git(&repo, &["switch", "-q", "-c", "feature"]);
        commit_at("f1", 2_500, &[]);
        git(&repo, &["switch", "-q", "main"]);
        commit_at("c3", 3_000, &[]);
        let data = super::load(&repo).unwrap();
        assert_eq!(data.commits.len(), 4);

        let data = check(&data, "no change");
        commit_at("c4", 4_000, &[]);
        let data = check(&data, "a new commit");
        git(&repo, &["branch", "old", "main~3"]);
        git(&repo, &["switch", "-q", "old"]);
        commit_at("o1", 1_500, &[]);
        commit_at("o2", 3_500, &[]);
        git(&repo, &["switch", "-q", "main"]);
        let data = check(&data, "a branch with older commits");
        git(&repo, &["branch", "-q", "-D", "feature"]);
        let data = check(&data, "deleting a branch");
        commit_at("c4 amended", 4_100, &["--amend"]);
        let data = check(&data, "an amend");
        let out = std::process::Command::new("git")
            .current_dir(&repo)
            .env("GIT_AUTHOR_DATE", "@5000 +0000")
            .env("GIT_COMMITTER_DATE", "@5000 +0000")
            .args(["merge", "-q", "--no-ff", "-m", "merge old", "old"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let data = check(&data, "a merge");
        git(&repo, &["tag", "v1", "main~1"]);
        git(&repo, &["switch", "-q", "--detach", "main~2"]);
        let data = check(&data, "a tag and a detached HEAD");
        assert!(data.commits.iter().all(|c| c.summary != "f1" && c.summary != "c4"));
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
    fn a_commit_is_pushed_when_a_remote_branch_has_it() {
        use crate::worktree::tests_support::{git, temp_repo};
        let (_tmp, repo) = temp_repo();
        let commit = |message: &str| git(&repo, &["commit", "-q", "--allow-empty", "-m", message]);
        let pushed = || {
            let data = super::load(&repo).unwrap();
            let mut names: Vec<_> = (0..data.commits.len()).filter(|&i| data.is_pushed(i)).map(|i| data.commits[i].summary.clone()).collect();
            names.sort();
            names.join(" ")
        };
        commit("a");
        commit("b");
        assert_eq!(pushed(), "", "no remote");
        git(&repo, &["remote", "add", "origin", "https://example.invalid/r.git"]);
        git(&repo, &["update-ref", "refs/remotes/origin/main", "HEAD~1"]);
        assert_eq!(pushed(), "a");
        // Through a merge on another remote branch.
        git(&repo, &["switch", "-q", "-c", "topic", "HEAD~1"]);
        commit("c");
        git(&repo, &["merge", "-q", "--no-ff", "-m", "d", "main"]);
        git(&repo, &["update-ref", "refs/remotes/origin/topic", "HEAD"]);
        git(&repo, &["switch", "-q", "main"]);
        commit("e");
        assert_eq!(pushed(), "a b c d");
    }

    #[test]
    fn formats_utc_and_offset() {
        assert_eq!(format_time(0, 0), "1970-01-01 00:00");
        // 2024-02-29 12:34 UTC, shown at +02:00.
        assert_eq!(format_time(1_709_210_040, 7200), "2024-02-29 14:34");
    }
}
