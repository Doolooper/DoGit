//! Branch and tag lists for the branch window: a tree by `/`, fuzzy search,
//! and checkout through the `git` CLI.
//!
//! UI-free: the window in `branch_picker.rs` only draws the rows built here.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::Result;
use gix::ObjectId;

use crate::fuzzy::fuzzy_match;
use crate::git::{RefKind, RefInfo, RepoData};
use crate::worktree::run_git;

/// One branch or tag.
#[derive(Debug, Clone)]
pub struct BranchRef {
    /// Name as git knows it: `feature/x`, `origin/feature/x`, `v1.0`.
    pub full: String,
    /// Name inside its section: the remote name is left out for remote branches.
    pub short: String,
    pub kind: RefKind,
    pub target: Option<ObjectId>,
    /// Tip commit time, seconds since the Unix epoch.
    pub time: Option<i64>,
    /// The checked-out branch.
    pub is_head: bool,
    /// The remote branch that a local one follows.
    pub upstream: Option<String>,
    /// Commits it has that its upstream has not, and the other way round, as
    /// last fetched. 0 until read (`Catalog::set_tracking`).
    pub ahead: u32,
    pub behind: u32,
}

/// A folder in a section's tree.
#[derive(Debug, Default)]
pub struct Folder {
    pub name: String,
    /// Path inside the section, e.g. `feature/KAT1-57967`; empty for the root.
    pub path: String,
    pub folders: Vec<Folder>,
    /// Indices into the section's `refs`.
    pub leaves: Vec<usize>,
    /// Number of branches anywhere below.
    pub count: usize,
    /// Newest tip time anywhere below.
    pub newest: Option<i64>,
}

#[derive(Debug)]
pub struct Section {
    /// Stable id for expanded-folder keys: `local`, `remote:origin`, `tags`.
    pub id: String,
    /// Header text: `Local`, `Remote · origin`, `Tags`.
    pub title: String,
    pub refs: Vec<BranchRef>,
    pub root: Folder,
}

/// All branches and tags of a repository, grouped and sorted.
#[derive(Debug)]
pub struct Catalog {
    pub sections: Vec<Section>,
}

/// One visible line of the window.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Header { section: usize },
    Folder { section: usize, key: String, name: String, depth: usize, count: usize, expanded: bool },
    Ref {
        section: usize,
        index: usize,
        depth: usize,
        /// Text to show: the last path segment in the tree, the full name in search results.
        label: String,
        /// Byte offsets in `label` to highlight.
        highlight: Vec<usize>,
    },
}

impl Catalog {
    pub fn new(repo: &RepoData) -> Self {
        let head = repo.head_branch.as_deref();
        let mut sections = Vec::new();

        let local = repo
            .local_branches
            .iter()
            .map(|r| to_ref(r, r.name.clone(), RefKind::Local, head == Some(r.name.as_str())))
            .collect();
        sections.push(Section::new("local".into(), "Local".into(), local));

        // Group remote branches by the remote they belong to. `remotes` is
        // longest first, so nested remote names win over their prefixes.
        let mut by_remote: Vec<(String, Vec<BranchRef>)> = Vec::new();
        for r in &repo.remote_branches {
            let remote = repo
                .remotes
                .iter()
                .find(|remote| r.name.len() > remote.len() + 1 && r.name.starts_with(remote.as_str()) && r.name.as_bytes()[remote.len()] == b'/')
                .cloned()
                .unwrap_or_else(|| r.name.split('/').next().unwrap_or_default().to_string());
            let short = r.name[remote.len()..].trim_start_matches('/').to_string();
            let entry = match by_remote.iter_mut().position(|(name, _)| *name == remote) {
                Some(i) => &mut by_remote[i].1,
                None => {
                    by_remote.push((remote.clone(), Vec::new()));
                    &mut by_remote.last_mut().expect("just pushed").1
                }
            };
            entry.push(to_ref(r, short, RefKind::Remote, false));
        }
        // `origin` first, then the others by name.
        by_remote.sort_by(|(a, _), (b, _)| (a != "origin", a).cmp(&(b != "origin", b)));
        for (remote, refs) in by_remote {
            sections.push(Section::new(format!("remote:{remote}"), format!("Remote · {remote}"), refs));
        }

        let tags = repo.tags.iter().map(|r| to_ref(r, r.name.clone(), RefKind::Tag, false)).collect();
        sections.push(Section::new("tags".into(), "Tags".into(), tags));

        Self { sections }
    }

    /// Folders expanded when the window first opens: every Local folder, and
    /// the folders on the way to the current branch.
    pub fn default_expanded(&self) -> HashSet<String> {
        let mut expanded = HashSet::new();
        for section in &self.sections {
            if section.id == "local" {
                collect_folder_keys(section, &section.root, &mut expanded);
            }
        }
        expanded
    }

    /// Rows for the tree view (empty search).
    pub fn tree_rows(&self, expanded: &HashSet<String>) -> Vec<Row> {
        let mut rows = Vec::new();
        for (s, section) in self.sections.iter().enumerate() {
            if section.refs.is_empty() {
                continue;
            }
            rows.push(Row::Header { section: s });
            push_folder(&mut rows, s, section, &section.root, 0, expanded);
        }
        rows
    }

    /// Rows for a search: full names, best match first, newest first on ties.
    pub fn search_rows(&self, query: &str) -> Vec<Row> {
        let mut rows = Vec::new();
        for (s, section) in self.sections.iter().enumerate() {
            let mut hits: Vec<(i32, Option<i64>, usize, Vec<usize>)> = section
                .refs
                .iter()
                .enumerate()
                .filter_map(|(i, r)| fuzzy_match(query, &r.full).map(|m| (m.score, r.time, i, m.positions)))
                .collect();
            if hits.is_empty() {
                continue;
            }
            hits.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(section.refs[a.2].full.cmp(&section.refs[b.2].full)));
            rows.push(Row::Header { section: s });
            for (_, _, index, highlight) in hits {
                rows.push(Row::Ref { section: s, index, depth: 0, label: section.refs[index].full.clone(), highlight });
            }
        }
        rows
    }

    pub fn get(&self, section: usize, index: usize) -> &BranchRef {
        &self.sections[section].refs[index]
    }

    /// The keys of the folders that contain the given ref.
    pub fn ancestor_keys(&self, section: usize, index: usize) -> Vec<String> {
        let s = &self.sections[section];
        let parts: Vec<&str> = s.refs[index].short.split('/').collect();
        (1..parts.len()).map(|n| folder_key(&s.id, &parts[..n].join("/"))).collect()
    }

    /// Where the current branch is, if it is a local branch.
    pub fn head(&self) -> Option<(usize, usize)> {
        self.sections.iter().enumerate().find_map(|(s, section)| section.refs.iter().position(|r| r.is_head).map(|i| (s, i)))
    }

    /// Where the ref with this name is in the section with this id.
    pub fn find(&self, section: &str, full: &str) -> Option<(usize, usize)> {
        let at = self.sections.iter().position(|s| s.id == section)?;
        self.sections[at].refs.iter().position(|r| r.full == full).map(|index| (at, index))
    }

    /// Without a ref, or with another name for it, until the repository is read again.
    pub fn change(&mut self, section: usize, index: usize, name: Option<&str>) {
        let s = &mut self.sections[section];
        let mut refs = std::mem::take(&mut s.refs);
        match name {
            Some(name) => (refs[index].full, refs[index].short) = (name.into(), name.into()),
            None => drop(refs.remove(index)),
        }
        *s = Section::new(std::mem::take(&mut s.id), std::mem::take(&mut s.title), refs);
    }

    /// With a new local branch, until the repository is read again. Says where it is.
    pub fn add(&mut self, name: &str, target: ObjectId, time: i64) -> Option<(usize, usize)> {
        let at = self.sections.iter().position(|s| s.id == "local")?;
        let s = &mut self.sections[at];
        let mut refs = std::mem::take(&mut s.refs);
        refs.push(BranchRef { full: name.into(), short: name.into(), kind: RefKind::Local, target: Some(target), time: Some(time), is_head: false, upstream: None, ahead: 0, behind: 0 });
        let index = refs.len() - 1;
        *s = Section::new(std::mem::take(&mut s.id), std::mem::take(&mut s.title), refs);
        Some((at, index))
    }

    /// How far each local branch is from its upstream: name to (ahead, behind).
    pub fn set_tracking(&mut self, tracking: &HashMap<String, (u32, u32)>) {
        for section in self.sections.iter_mut().filter(|section| section.id == "local") {
            for branch in &mut section.refs {
                (branch.ahead, branch.behind) = tracking.get(&branch.full).copied().unwrap_or_default();
            }
        }
    }

    pub fn local_names(&self) -> HashSet<&str> {
        self.sections.iter().filter(|s| s.id == "local").flat_map(|s| s.refs.iter().map(|r| r.full.as_str())).collect()
    }

    /// What checking out a ref would do.
    pub fn checkout_plan(&self, section: usize, index: usize) -> Checkout {
        let r = self.get(section, index);
        match r.kind {
            RefKind::Local | RefKind::Head if r.is_head => Checkout::AlreadyThere,
            RefKind::Local | RefKind::Head => Checkout::Switch(r.full.clone()),
            RefKind::Remote => {
                if self.local_names().contains(r.short.as_str()) {
                    Checkout::Switch(r.short.clone())
                } else {
                    Checkout::Track(r.full.clone())
                }
            }
            RefKind::Tag | RefKind::Bisect => Checkout::Detach(r.full.clone()),
        }
    }
}

impl Section {
    fn new(id: String, title: String, refs: Vec<BranchRef>) -> Self {
        let mut root = Folder::default();
        for (i, r) in refs.iter().enumerate() {
            let parts: Vec<&str> = r.short.split('/').collect();
            let mut folder = &mut root;
            for (depth, part) in parts[..parts.len() - 1].iter().enumerate() {
                let pos = match folder.folders.iter().position(|f| f.name == *part) {
                    Some(pos) => pos,
                    None => {
                        folder.folders.push(Folder { name: part.to_string(), path: parts[..=depth].join("/"), ..Default::default() });
                        folder.folders.len() - 1
                    }
                };
                folder = &mut folder.folders[pos];
            }
            folder.leaves.push(i);
        }
        finish(&mut root, &refs);
        Self { id, title, refs, root }
    }
}

/// Fill in counts and newest times, then sort: folders and branches newest first.
fn finish(folder: &mut Folder, refs: &[BranchRef]) {
    for child in &mut folder.folders {
        finish(child, refs);
    }
    folder.leaves.sort_by(|&a, &b| refs[b].time.cmp(&refs[a].time).then_with(|| refs[a].short.cmp(&refs[b].short)));
    folder.folders.sort_by(|a, b| b.newest.cmp(&a.newest).then_with(|| a.name.cmp(&b.name)));
    folder.count = folder.leaves.len() + folder.folders.iter().map(|f| f.count).sum::<usize>();
    folder.newest = folder
        .leaves
        .iter()
        .map(|&i| refs[i].time)
        .chain(folder.folders.iter().map(|f| f.newest))
        .max()
        .flatten();
}

fn to_ref(r: &RefInfo, short: String, kind: RefKind, is_head: bool) -> BranchRef {
    BranchRef { full: r.name.clone(), short, kind, target: r.target, time: r.time, is_head, upstream: r.upstream.clone(), ahead: 0, behind: 0 }
}

pub fn folder_key(section_id: &str, path: &str) -> String {
    format!("{section_id}\u{0}{path}")
}

fn collect_folder_keys(section: &Section, folder: &Folder, out: &mut HashSet<String>) {
    for child in &folder.folders {
        out.insert(folder_key(&section.id, &child.path));
        collect_folder_keys(section, child, out);
    }
}

fn push_folder(rows: &mut Vec<Row>, s: usize, section: &Section, folder: &Folder, depth: usize, expanded: &HashSet<String>) {
    for child in &folder.folders {
        let key = folder_key(&section.id, &child.path);
        let open = expanded.contains(&key);
        rows.push(Row::Folder { section: s, key, name: child.name.clone(), depth, count: child.count, expanded: open });
        if open {
            push_folder(rows, s, section, child, depth + 1, expanded);
        }
    }
    for &i in &folder.leaves {
        let label = section.refs[i].short.rsplit('/').next().unwrap_or_default().to_string();
        rows.push(Row::Ref { section: s, index: i, depth, label, highlight: Vec::new() });
    }
}

/// What a checkout does, decided before running it so the UI can confirm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Checkout {
    AlreadyThere,
    /// `git switch <local branch>`
    Switch(String),
    /// `git switch --track <remote branch>`: creates the local branch.
    Track(String),
    /// `git switch --detach <tag>`
    Detach(String),
}

impl Checkout {
    pub fn needs_confirmation(&self) -> bool {
        matches!(self, Checkout::Detach(_))
    }
}

/// Run a checkout. Git refuses when uncommitted changes would be overwritten;
/// its message is the error.
pub fn checkout(repo: &Path, plan: &Checkout) -> Result<()> {
    match plan {
        Checkout::AlreadyThere => Ok(()),
        Checkout::Switch(name) => run_git(repo, &["switch", "--no-guess", name], None).map(drop),
        Checkout::Track(remote_branch) => run_git(repo, &["switch", "--track", remote_branch], None).map(drop),
        Checkout::Detach(tag) => run_git(repo, &["switch", "--detach", &format!("refs/tags/{tag}")], None).map(drop),
    }
}

/// Short age like `5 m`, `2 h`, `3 d`, `5 w`, `4 mo`, `2 y`.
pub fn relative_age(now: i64, time: i64) -> String {
    let secs = (now - time).max(0);
    let (value, unit) = match secs {
        s if s < 3600 => (s / 60, "m"),
        s if s < 86_400 => (s / 3600, "h"),
        s if s < 14 * 86_400 => (s / 86_400, "d"),
        s if s < 60 * 86_400 => (s / (7 * 86_400), "w"),
        s if s < 365 * 86_400 => (s / (30 * 86_400), "mo"),
        s => (s / (365 * 86_400), "y"),
    };
    format!("{value} {unit}")
}

/// The folder that a row is in.
pub fn parent(rows: &[Row], i: usize) -> Option<usize> {
    let depth = |row: &Row| match row {
        Row::Folder { depth, .. } | Row::Ref { depth, .. } => *depth,
        Row::Header { .. } => 0,
    };
    let above = depth(&rows[i]).checked_sub(1)?;
    (0..i).rev().find(|&j| matches!(&rows[j], Row::Folder { depth, .. } if *depth == above))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use crate::worktree::tests_support::{git, temp_repo};

    fn info(name: &str, time: i64) -> RefInfo {
        RefInfo { name: name.into(), target: None, time: Some(time), upstream: None }
    }

    fn repo_data(local: &[(&str, i64)], remote: &[(&str, i64)], remotes: &[&str], head: Option<&str>) -> RepoData {
        let dir = std::env::temp_dir();
        let handle = gix::ThreadSafeRepository::discover(env!("CARGO_MANIFEST_DIR")).expect("DoGit's own repository");
        RepoData {
            handle,
            path: dir,
            head_branch: head.map(String::from),
            head_id: None,
            local_branches: local.iter().map(|&(n, t)| info(n, t)).collect(),
            remotes: remotes.iter().map(|s| s.to_string()).collect(),
            default_remote_branches: Vec::new(),
            remote_branches: remote.iter().map(|&(n, t)| info(n, t)).collect(),
            tags: vec![info("v1.0", 1)],
            commits: Vec::new(),
            labels: HashMap::new(),
            index_of: HashMap::new(),
            bisect: None,
        }
    }

    fn names(rows: &[Row], catalog: &Catalog) -> Vec<String> {
        rows.iter()
            .map(|row| match row {
                Row::Header { section } => format!("# {}", catalog.sections[*section].title),
                Row::Folder { name, depth, count, expanded, .. } => {
                    format!("{}{}{name}/ ({count})", "  ".repeat(*depth), if *expanded { "v " } else { "> " })
                }
                Row::Ref { label, depth, .. } => format!("{}{label}", "  ".repeat(*depth)),
            })
            .collect()
    }

    #[test]
    fn builds_tree_newest_first_with_counts() {
        let data = repo_data(
            &[("main", 5), ("feature/a", 10), ("feature/deep/x", 30), ("feature/b", 20), ("bugfix/old", 1)],
            &[("origin/main", 5), ("origin/feature/a", 10), ("upstream/main", 2)],
            &["origin", "upstream"],
            Some("feature/b"),
        );
        let catalog = Catalog::new(&data);
        let mut expanded = catalog.default_expanded();
        let rows = catalog.tree_rows(&expanded);
        assert_eq!(
            names(&rows, &catalog),
            [
                "# Local",
                "v feature/ (3)",
                "  v deep/ (1)",
                "    x",
                "  b",
                "  a",
                "v bugfix/ (1)",
                "  old",
                "main",
                "# Remote · origin",
                "> feature/ (1)",
                "main",
                "# Remote · upstream",
                "main",
                "# Tags",
                "v1.0",
            ]
        );
        assert_eq!(catalog.head(), Some((0, 3)));
        assert_eq!(catalog.sections[0].refs[3].full, "feature/b");

        // Expanding a remote folder shows the branch without the remote name.
        expanded.insert(folder_key("remote:origin", "feature"));
        let rows = catalog.tree_rows(&expanded);
        assert_eq!(names(&rows, &catalog).iter().filter(|n| *n == "  a").count(), 2);
        assert_eq!(catalog.ancestor_keys(0, 2), vec![folder_key("local", "feature"), folder_key("local", "feature/deep")]);
    }

    #[test]
    fn search_is_flat_ranked_and_highlighted() {
        let data = repo_data(
            &[("feature/KAT1-57910", 10), ("feature/other-57910", 20), ("main", 5)],
            &[("origin/feature/KAT1-57910", 10)],
            &["origin"],
            Some("main"),
        );
        let catalog = Catalog::new(&data);
        let rows = catalog.search_rows("kat579");
        assert_eq!(names(&rows, &catalog), ["# Local", "feature/KAT1-57910", "# Remote · origin", "origin/feature/KAT1-57910"]);
        let Row::Ref { highlight, .. } = &rows[1] else { panic!() };
        assert_eq!(highlight, &vec![8, 9, 10, 13, 14, 15]);

        // Equal scores: newest first.
        let rows = catalog.search_rows("57910");
        assert_eq!(names(&rows, &catalog)[1..3], ["feature/other-57910", "feature/KAT1-57910"]);
        assert!(catalog.search_rows("zzz").is_empty());
    }

    #[test]
    fn checkout_plans() {
        let data = repo_data(&[("main", 1), ("feature/a", 1)], &[("origin/feature/a", 1), ("origin/feature/b", 1)], &["origin"], Some("main"));
        let catalog = Catalog::new(&data);
        let local = &catalog.sections[0];
        let main = local.refs.iter().position(|r| r.full == "main").unwrap();
        let a = local.refs.iter().position(|r| r.full == "feature/a").unwrap();
        assert_eq!(catalog.checkout_plan(0, main), Checkout::AlreadyThere);
        assert_eq!(catalog.checkout_plan(0, a), Checkout::Switch("feature/a".into()));
        let remote = &catalog.sections[1];
        let ra = remote.refs.iter().position(|r| r.short == "feature/a").unwrap();
        let rb = remote.refs.iter().position(|r| r.short == "feature/b").unwrap();
        assert_eq!(catalog.checkout_plan(1, ra), Checkout::Switch("feature/a".into()));
        assert_eq!(catalog.checkout_plan(1, rb), Checkout::Track("origin/feature/b".into()));
        assert_eq!(catalog.checkout_plan(2, 0), Checkout::Detach("v1.0".into()));
        assert!(catalog.checkout_plan(2, 0).needs_confirmation());
    }

    #[test]
    fn changes_a_branch_before_it_is_read_again() {
        let data = repo_data(&[("main", 1), ("feature/a", 2), ("feature/b", 3)], &[], &[], Some("main"));
        let mut catalog = Catalog::new(&data);
        let shown = |catalog: &Catalog| names(&catalog.tree_rows(&catalog.default_expanded()), catalog)[1..].join(" ");
        let (section, index) = catalog.find("local", "feature/a").unwrap();
        catalog.change(section, index, Some("fix/a"));
        assert_eq!(shown(&catalog), "v feature/ (1)   b v fix/ (1)   a main # Tags v1.0");
        let (section, index) = catalog.find("local", "feature/b").unwrap();
        catalog.change(section, index, None);
        let (section, index) = catalog.add("fix/new", ObjectId::null(gix::hash::Kind::Sha1), 99).unwrap();
        assert_eq!((catalog.get(section, index).full.as_str(), catalog.ancestor_keys(section, index)), ("fix/new", vec![folder_key("local", "fix")]));
        catalog.change(section, index, None);
        assert_eq!(shown(&catalog), "v fix/ (1)   a main # Tags v1.0");
        assert_eq!((catalog.find("local", "feature/b"), catalog.find("tags", "main")), (None, None));
    }

    #[test]
    fn ages() {
        assert_eq!(relative_age(1000, 1000 - 120), "2 m");
        assert_eq!(relative_age(100_000, 100_000 - 7200), "2 h");
        assert_eq!(relative_age(10_000_000, 10_000_000 - 3 * 86_400), "3 d");
        assert_eq!(relative_age(100_000_000, 100_000_000 - 800 * 86_400), "2 y");
    }

    #[test]
    fn checkout_runs_git() {
        let (_tmp, repo) = temp_repo();
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "first"]);
        git(&repo, &["branch", "feature/a"]);
        git(&repo, &["tag", "v1"]);
        // A fake remote-tracking branch is enough for `switch --track`.
        git(&repo, &["remote", "add", "origin", "https://example.invalid/repo.git"]);
        git(&repo, &["update-ref", "refs/remotes/origin/feature/b", "HEAD"]);

        let current = |repo: &Path| git(repo, &["rev-parse", "--abbrev-ref", "HEAD"]).trim().to_string();
        checkout(&repo, &Checkout::Switch("feature/a".into())).unwrap();
        assert_eq!(current(&repo), "feature/a");
        checkout(&repo, &Checkout::Track("origin/feature/b".into())).unwrap();
        assert_eq!(current(&repo), "feature/b");
        assert_eq!(git(&repo, &["config", "branch.feature/b.remote"]).trim(), "origin");
        checkout(&repo, &Checkout::Detach("v1".into())).unwrap();
        assert_eq!(current(&repo), "HEAD");
        assert!(checkout(&repo, &Checkout::Switch("missing".into())).is_err());
    }

    #[test]
    fn finds_the_folder_a_row_is_in() {
        let leaf = |depth| Row::Ref { section: 0, index: 0, depth, label: String::new(), highlight: Vec::new() };
        let folder = |depth| Row::Folder { section: 0, key: String::new(), name: String::new(), depth, count: 1, expanded: true };
        // 0 header, 1 folder, 2 folder inside, 3 leaf in that, 4 leaf in 1, 5 leaf, 6 header, 7 leaf.
        let rows = vec![Row::Header { section: 0 }, folder(0), folder(1), leaf(2), leaf(1), leaf(0), Row::Header { section: 1 }, leaf(0)];
        assert_eq!(parent(&rows, 3), Some(2));
        assert_eq!(parent(&rows, 4), Some(1));
        assert_eq!(parent(&rows, 2), Some(1));
        assert_eq!(parent(&rows, 5), None);
    }
}
