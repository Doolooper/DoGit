//! Commit graph layout: which lane (column) each commit sits in, and which
//! line segments to draw in each row.
//!
//! The layout is computed once per load and is independent of the UI. Each row
//! only describes its own segments, so a virtualized list can draw any row on
//! its own without looking at its neighbours.

use std::collections::{HashMap, HashSet};

use gix::ObjectId;

use crate::git::CommitInfo;

/// Vertical position inside a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Y {
    Top,
    Center,
    Bottom,
}

/// A straight line inside one row, from one lane to another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub from_lane: usize,
    pub from_y: Y,
    pub to_lane: usize,
    pub to_y: Y,
    /// The lane whose colour the line takes.
    pub color_lane: usize,
}

pub struct GraphRow {
    /// Lane of the commit's dot.
    pub lane: usize,
    pub segments: Vec<Segment>,
    /// Number of lanes in use in this row, for the column width.
    pub width: usize,
}

/// Lay out commits that are ordered children before parents.
pub fn layout(commits: &[CommitInfo]) -> Vec<GraphRow> {
    layout_refs(&commits.iter().collect::<Vec<_>>())
}

/// Lay out only the commits at `rows` (ascending indices into `commits`), e.g. those
/// the first-parent line of HEAD. Parents outside the subset get no line.
pub fn layout_subset(commits: &[CommitInfo], rows: &[usize]) -> Vec<GraphRow> {
    layout_refs(&rows.iter().map(|&i| &commits[i]).collect::<Vec<_>>())
}

/// Indices (ascending) of `from` and its first parent, that one's first parent, and so on:
/// the commits made on the branch itself, each merge as a single commit (`git log --first-parent`).
pub fn first_parent_line(commits: &[CommitInfo], index_of: &HashMap<ObjectId, usize>, from: ObjectId) -> Vec<usize> {
    let mut rows = Vec::new();
    let mut next = index_of.get(&from).copied();
    while let Some(i) = next {
        rows.push(i);
        next = commits[i].parents.first().and_then(|p| index_of.get(p).copied());
    }
    rows.sort_unstable();
    rows
}

fn layout_refs(commits: &[&CommitInfo]) -> Vec<GraphRow> {
    // lanes[i] = the commit that lane i is waiting for.
    let mut lanes: Vec<Option<ObjectId>> = Vec::new();
    let mut rows = Vec::with_capacity(commits.len());
    let known: HashSet<ObjectId> = commits.iter().map(|c| c.id).collect();

    for &commit in commits {
        let mut segments = Vec::new();

        // Lanes that were waiting for this commit join at its dot.
        let waiting: Vec<usize> = lanes
            .iter()
            .enumerate()
            .filter(|(_, l)| **l == Some(commit.id))
            .map(|(i, _)| i)
            .collect();
        let lane = match waiting.first() {
            Some(&first) => first,
            None => free_lane(&mut lanes),
        };
        for &i in &waiting {
            segments.push(Segment { from_lane: i, from_y: Y::Top, to_lane: lane, to_y: Y::Center, color_lane: i });
            lanes[i] = None;
        }

        // Lanes that just pass through this row.
        for (i, l) in lanes.iter().enumerate() {
            if l.is_some() && i != lane {
                segments.push(Segment { from_lane: i, from_y: Y::Top, to_lane: i, to_y: Y::Bottom, color_lane: i });
            }
        }

        // Parents that are not in the loaded history (e.g. a shallow clone) get no line.
        let parents: Vec<ObjectId> = commit.parents.iter().copied().filter(|p| known.contains(p)).collect();
        if let Some((&first, rest)) = parents.split_first() {
            lanes[lane] = Some(first);
            segments.push(Segment { from_lane: lane, from_y: Y::Center, to_lane: lane, to_y: Y::Bottom, color_lane: lane });
            for &parent in rest {
                let target = match lanes.iter().position(|l| *l == Some(parent)) {
                    Some(existing) => existing,
                    None => {
                        let new_lane = free_lane(&mut lanes);
                        lanes[new_lane] = Some(parent);
                        new_lane
                    }
                };
                segments.push(Segment {
                    from_lane: lane,
                    from_y: Y::Center,
                    to_lane: target,
                    to_y: Y::Bottom,
                    color_lane: target,
                });
            }
        }

        let width = lanes.len().max(lane + 1);
        while matches!(lanes.last(), Some(None)) {
            lanes.pop();
        }
        rows.push(GraphRow { lane, segments, width });
    }
    rows
}

fn free_lane(lanes: &mut Vec<Option<ObjectId>>) -> usize {
    match lanes.iter().position(Option::is_none) {
        Some(i) => i,
        None => {
            lanes.push(None);
            lanes.len() - 1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> ObjectId {
        ObjectId::from_bytes_or_panic(&[n; 20])
    }

    fn commit(n: u8, parents: &[u8]) -> CommitInfo {
        CommitInfo {
            id: id(n),
            parents: parents.iter().map(|&p| id(p)).collect(),
            summary: String::new(),
            message: String::new(),
            author_name: String::new(),
            author_email: String::new(),
            time_seconds: 0,
            time_offset: 0,
        }
    }

    #[test]
    fn linear_history_stays_in_lane_zero() {
        let rows = layout(&[commit(3, &[2]), commit(2, &[1]), commit(1, &[])]);
        assert!(rows.iter().all(|r| r.lane == 0));
        assert!(rows[2].segments.iter().all(|s| s.to_y != Y::Bottom));
    }

    #[test]
    fn first_parent_line_is_a_single_lane() {
        // 5 is on another branch from 2; 4 merges 3 and 2; both come from 1.
        let commits = [commit(5, &[2]), commit(4, &[3, 2]), commit(3, &[1]), commit(2, &[1]), commit(1, &[])];
        let index_of: HashMap<ObjectId, usize> = commits.iter().enumerate().map(|(i, c)| (c.id, i)).collect();
        assert!(first_parent_line(&commits, &index_of, id(9)).is_empty());

        // First parents only: 4 → 3 → 1, a single lane.
        let line = first_parent_line(&commits, &index_of, id(4));
        assert_eq!(line, vec![1, 2, 4]);
        assert!(layout_subset(&commits, &line).iter().all(|r| r.lane == 0 && r.width == 1));

        // The subset layout matches laying out those commits alone.
        let rows = layout_subset(&commits, &[1, 2, 3, 4]);
        assert_eq!(rows.iter().map(|r| r.lane).collect::<Vec<_>>(), vec![0, 0, 1, 0]);
    }

    #[test]
    fn merge_opens_and_closes_a_second_lane() {
        // 4 merges 3 and 2; both come from 1.
        let rows = layout(&[commit(4, &[3, 2]), commit(3, &[1]), commit(2, &[1]), commit(1, &[])]);
        assert_eq!(rows.iter().map(|r| r.lane).collect::<Vec<_>>(), vec![0, 0, 1, 0]);
        // Both lanes join at commit 1.
        let joins = rows[3].segments.iter().filter(|s| s.to_lane == 0 && s.to_y == Y::Center).count();
        assert_eq!(joins, 2);
    }
}
