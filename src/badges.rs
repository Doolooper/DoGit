//! Which branch and tag badges a history row shows (UI.md section 7).
//!
//! A local branch and its upstream on the same commit merge into one
//! badge; among remote branches only upstreams and default branches get
//! their own; a row shows at most `MAX_BADGES`, and the rest fold into a
//! `+N` chip. UI-free: `app.rs` paints the result.

use std::collections::{HashMap, HashSet};

use gix::ObjectId;

use crate::git::{RefKind, RefLabel, RepoData};

pub const MAX_BADGES: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Badge {
    /// `Head` only for a detached HEAD.
    pub kind: RefKind,
    /// Full ref name, for the tooltip and the branch window.
    pub full: String,
    /// Everything up to and including the last `/`, drawn dimmer. May be empty.
    pub prefix: String,
    /// The last `/` segment.
    pub name: String,
    /// The checked-out branch, or a detached HEAD.
    pub current: bool,
    /// The upstream merged into this badge because it is on the same commit.
    pub synced_with: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RowBadges {
    pub badges: Vec<Badge>,
    /// Full names of refs folded into the `+N` chip.
    pub folded: Vec<String>,
}

impl Badge {
    /// What it is, for its tooltip.
    pub fn about(&self) -> String {
        let mut tip = match self.kind {
            RefKind::Head => "HEAD (detached)".to_string(),
            RefKind::Local => format!("Branch {}", self.full),
            RefKind::Remote => format!("Remote branch {}", self.full),
            RefKind::Tag => format!("Tag {}", self.full),
            RefKind::Bisect => format!("Marked {} in the bisect", self.full.trim_start_matches("bisect: ")),
        };
        if self.current && self.kind == RefKind::Local {
            tip.push_str(" (checked out)");
        }
        if let Some(upstream) = &self.synced_with {
            tip.push_str(&format!("\nIn sync with {upstream}"));
        }
        tip
    }
}

impl Badge {
    /// Places found in `full` (as a search marks them), split into those in
    /// `prefix` and those in `name`, each from the start of its own part.
    pub fn split_marks(&self, marks: &[usize]) -> (Vec<usize>, Vec<usize>) {
        let cut = self.prefix.len();
        (marks.iter().copied().filter(|&at| at < cut).collect(), marks.iter().filter_map(|&at| at.checked_sub(cut)).collect())
    }
}

impl RowBadges {
    /// The refs behind the `+N` chip, for its tooltip.
    pub fn about_folded(&self) -> String {
        const SHOWN: usize = 15;
        let mut text = self.folded.iter().take(SHOWN).cloned().collect::<Vec<_>>().join("\n");
        if self.folded.len() > SHOWN {
            text.push_str(&format!("\n… and {} more", self.folded.len() - SHOWN));
        }
        text.push_str("\n\nClick to open in the branch window");
        text
    }
}

/// What the badge rules need to know about the repository.
#[derive(Debug, Default)]
pub struct BadgeRules {
    pub head_branch: Option<String>,
    /// Local branch → its remote-tracking upstream.
    pub upstream_of: HashMap<String, String>,
    /// Remote branches that are some local branch's upstream.
    pub upstreams: HashSet<String>,
    /// Each remote's default branch.
    pub defaults: HashSet<String>,
}

impl BadgeRules {
    pub fn new(repo: &RepoData) -> Self {
        let upstream_of: HashMap<String, String> = repo
            .local_branches
            .iter()
            .filter_map(|r| r.upstream.clone().map(|u| (r.name.clone(), u)))
            .collect();
        Self {
            head_branch: repo.head_branch.clone(),
            upstreams: upstream_of.values().cloned().collect(),
            upstream_of,
            defaults: repo.default_remote_branches.iter().cloned().collect(),
        }
    }

    /// Badges for one commit's labels.
    pub fn row(&self, labels: &[RefLabel]) -> RowBadges {
        let names_of = |kind: RefKind| {
            let mut names: Vec<&str> = labels.iter().filter(|l| l.kind == kind).map(|l| l.name.as_str()).collect();
            names.sort_by_key(|n| n.to_lowercase());
            names
        };
        let locals = names_of(RefKind::Local);
        let remotes = names_of(RefKind::Remote);
        let tags = names_of(RefKind::Tag);

        let mut current = Vec::new();
        let mut others = Vec::new();
        let mut merged: HashSet<&str> = HashSet::new();

        if labels.iter().any(|l| l.kind == RefKind::Head) {
            current.push(badge(RefKind::Head, "HEAD", true, None));
        }
        for local in locals {
            let synced = self.upstream_of.get(local).filter(|u| remotes.contains(&u.as_str())).cloned();
            if let Some(u) = &synced {
                merged.insert(remotes[remotes.iter().position(|r| r == u).expect("checked above")]);
            }
            let is_current = self.head_branch.as_deref() == Some(local);
            let b = badge(RefKind::Local, local, is_current, synced);
            if is_current { current.push(b) } else { others.push(b) }
        }
        others.extend(tags.iter().map(|t| badge(RefKind::Tag, t, false, None)));
        // A bisect's marks come first: they are what matters while it runs.
        for mark in names_of(RefKind::Bisect).into_iter().rev() {
            others.insert(0, badge(RefKind::Bisect, mark, false, None));
        }

        let mut folded = Vec::new();
        for remote in remotes {
            if merged.contains(remote) {
                continue;
            }
            if self.upstreams.contains(remote) || self.defaults.contains(remote) {
                others.push(badge(RefKind::Remote, remote, false, None));
            } else {
                folded.push(remote.to_string());
            }
        }

        let mut badges = current;
        badges.extend(others);
        if badges.len() > MAX_BADGES {
            let overflow: Vec<String> = badges.drain(MAX_BADGES..).map(|b| b.full).collect();
            folded.splice(0..0, overflow);
        }
        RowBadges { badges, folded }
    }

    /// Badges for every labelled commit of a loaded repository.
    pub fn all(&self, labels: &HashMap<ObjectId, Vec<RefLabel>>) -> HashMap<ObjectId, RowBadges> {
        labels.iter().map(|(id, l)| (*id, self.row(l))).filter(|(_, r)| !r.badges.is_empty() || !r.folded.is_empty()).collect()
    }
}

fn badge(kind: RefKind, full: &str, current: bool, synced_with: Option<String>) -> Badge {
    let (prefix, name) = match full.rfind('/') {
        Some(i) => (full[..=i].to_string(), full[i + 1..].to_string()),
        None => (String::new(), full.to_string()),
    };
    Badge { kind, full: full.to_string(), prefix, name, current, synced_with }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(head: Option<&str>, upstreams: &[(&str, &str)], defaults: &[&str]) -> BadgeRules {
        let upstream_of: HashMap<String, String> = upstreams.iter().map(|(l, u)| (l.to_string(), u.to_string())).collect();
        BadgeRules {
            head_branch: head.map(String::from),
            upstreams: upstream_of.values().cloned().collect(),
            upstream_of,
            defaults: defaults.iter().map(|s| s.to_string()).collect(),
        }
    }

    fn labels(list: &[(RefKind, &str)]) -> Vec<RefLabel> {
        list.iter().map(|(kind, name)| RefLabel { name: name.to_string(), kind: *kind }).collect()
    }

    fn shown(row: &RowBadges) -> Vec<String> {
        row.badges
            .iter()
            .map(|b| {
                let mut s = b.full.clone();
                if b.current {
                    s.insert(0, '*');
                }
                if let Some(u) = &b.synced_with {
                    s.push_str(&format!(" ~{u}"));
                }
                s
            })
            .collect()
    }

    use RefKind::{Head, Local, Remote, Tag};

    #[test]
    fn local_and_upstream_on_same_commit_merge() {
        let r = rules(Some("main"), &[("main", "origin/main")], &["origin/main"]);
        let row = r.row(&labels(&[(Remote, "origin/main"), (Local, "main")]));
        assert_eq!(shown(&row), ["*main ~origin/main"]);
        assert!(row.folded.is_empty());
    }

    #[test]
    fn search_marks_split_between_prefix_and_name() {
        let found = badge(Remote, "origin/feature/x", false, None);
        // "ure/x" found at 11..16 of "origin/feature/x": the end of the prefix and the name.
        assert_eq!(found.split_marks(&[11, 12, 13, 14, 15]), (vec![11, 12, 13, 14], vec![0]));
        assert_eq!(badge(Tag, "v1", false, None).split_marks(&[0, 1]), (vec![], vec![0, 1]));
    }

    #[test]
    fn tooltips_have_the_full_names() {
        let r = rules(Some("feature/x"), &[("feature/x", "origin/feature/x")], &[]);
        let row = r.row(&labels(&[(Local, "feature/x"), (Remote, "origin/feature/x"), (Tag, "v1")]));
        let about: Vec<String> = row.badges.iter().map(Badge::about).collect();
        assert!(about.contains(&"Branch feature/x (checked out)\nIn sync with origin/feature/x".to_string()), "{about:?}");
        assert!(about.contains(&"Tag v1".to_string()), "{about:?}");
        let many = RowBadges { badges: Vec::new(), folded: (0..17).map(|i| format!("b{i}")).collect() };
        let text = many.about_folded();
        assert!(text.starts_with("b0\nb1\n") && text.contains("b14\n… and 2 more\n") && !text.contains("b15"), "{text}");
    }

    #[test]
    fn upstream_on_another_commit_shows_alone() {
        let r = rules(Some("feature/x"), &[("feature/x", "origin/feature/x")], &[]);
        let row = r.row(&labels(&[(Remote, "origin/feature/x")]));
        assert_eq!(shown(&row), ["origin/feature/x"]);
    }

    #[test]
    fn unrelated_remote_branches_fold() {
        let r = rules(Some("main"), &[], &["origin/main"]);
        let row = r.row(&labels(&[(Remote, "origin/bugfix/KAT1-1"), (Remote, "origin/feature/y")]));
        assert!(row.badges.is_empty());
        assert_eq!(row.folded, ["origin/bugfix/KAT1-1", "origin/feature/y"]);
    }

    #[test]
    fn default_branch_shows() {
        let r = rules(Some("feature/x"), &[], &["origin/main"]);
        let row = r.row(&labels(&[(Remote, "origin/main"), (Remote, "origin/other")]));
        assert_eq!(shown(&row), ["origin/main"]);
        assert_eq!(row.folded, ["origin/other"]);
    }

    #[test]
    fn order_and_limit() {
        let r = rules(Some("main"), &[], &["origin/main"]);
        let row = r.row(&labels(&[
            (Remote, "origin/main"),
            (Tag, "v2"),
            (Local, "zeta"),
            (Local, "main"),
            (Local, "alpha"),
            (Remote, "origin/x"),
        ]));
        assert_eq!(shown(&row), ["*main", "alpha", "zeta"]);
        assert_eq!(row.folded, ["v2", "origin/main", "origin/x"]);
    }

    #[test]
    fn detached_head_comes_first() {
        let r = rules(None, &[], &[]);
        let row = r.row(&labels(&[(Tag, "v1"), (Head, "HEAD")]));
        assert_eq!(shown(&row), ["*HEAD", "v1"]);
        assert_eq!(row.badges[0].kind, Head);
    }

    #[test]
    fn splits_prefix_and_name() {
        let b = badge(Local, "bugfix/sub/KAT1-58123", false, None);
        assert_eq!((b.prefix.as_str(), b.name.as_str()), ("bugfix/sub/", "KAT1-58123"));
        let b = badge(Local, "main", false, None);
        assert_eq!((b.prefix.as_str(), b.name.as_str()), ("", "main"));
    }

    #[test]
    fn all_skips_empty_rows() {
        let r = rules(None, &[], &[]);
        let mut map = HashMap::new();
        map.insert(ObjectId::null(gix::hash::Kind::Sha1), Vec::new());
        assert!(r.all(&map).is_empty());
    }
}
