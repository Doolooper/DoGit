//! Commit graph layout: which lane (column) each commit sits in, and which
//! line segments to draw in each row.
//!
//! The layout is computed once per load and is independent of the UI. Any row
//! can be asked for on its own (`Graph::row`), so a virtualized list draws only
//! the visible rows without looking at their neighbours.
//!
//! Storage is compact because large histories have many lanes open at once
//! (244 in a 252k-commit repository): a lane that only passes through rows is
//! kept as one span, not as a segment in every row it crosses. Storing every
//! segment took over 1 GB there.

use std::collections::{HashMap, HashSet};

use gix::ObjectId;

use crate::git::CommitInfo;

/// Rows per block in the index from rows to the spans crossing them.
const BLOCK: usize = 64;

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
    pub from_lane: u16,
    pub from_y: Y,
    pub to_lane: u16,
    pub to_y: Y,
    /// The lane whose colour the line takes.
    pub color_lane: u16,
}

/// One row, built on demand by `Graph::row`.
pub struct GraphRow {
    /// Lane of the commit's dot.
    pub lane: usize,
    pub segments: Vec<Segment>,
}

/// The laid-out graph of a whole history.
#[derive(Default)]
pub struct Graph {
    rows: Vec<RowInfo>,
    /// Lines that start or end at a dot, for all rows; `RowInfo::own_start` indexes them.
    own: Vec<Segment>,
    /// Lanes that pass straight through rows `rows.start..rows.end`.
    spans: Vec<Span>,
    /// For each block of `BLOCK` rows, the spans that cross any of its rows.
    blocks: Vec<Vec<u32>>,
    max_width: usize,
}

struct RowInfo {
    lane: u16,
    /// First of this row's segments in `own`; they end where the next row's start.
    own_start: u32,
}

struct Span {
    lane: u16,
    start: u32,
    end: u32,
}

impl Graph {
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// `len` rows with a dot each and no lines, for commits picked from all
    /// over the history (a search).
    pub fn dots(len: usize) -> Graph {
        Graph {
            rows: (0..len).map(|_| RowInfo { lane: 0, own_start: 0 }).collect(),
            blocks: vec![Vec::new(); len.div_ceil(BLOCK)],
            max_width: 1,
            ..Graph::default()
        }
    }

    /// The most lanes any row uses.
    pub fn max_width(&self) -> usize {
        self.max_width
    }

    pub fn row(&self, i: usize) -> GraphRow {
        let info = &self.rows[i];
        let own_end = self.rows.get(i + 1).map_or(self.own.len(), |next| next.own_start as usize);
        let mut segments = self.own[info.own_start as usize..own_end].to_vec();
        let row = i as u32;
        for &s in &self.blocks[i / BLOCK] {
            let span = &self.spans[s as usize];
            if span.start <= row && row < span.end {
                segments.push(Segment {
                    from_lane: span.lane,
                    from_y: Y::Top,
                    to_lane: span.lane,
                    to_y: Y::Bottom,
                    color_lane: span.lane,
                });
            }
        }
        GraphRow { lane: info.lane.into(), segments }
    }

    /// Every row in order.
    #[cfg(test)]
    pub fn rows(&self) -> impl Iterator<Item = GraphRow> + '_ {
        (0..self.len()).map(|i| self.row(i))
    }

    /// Approximate heap use in bytes.
    #[cfg(test)]
    pub fn heap_bytes(&self) -> usize {
        self.rows.capacity() * std::mem::size_of::<RowInfo>()
            + self.own.capacity() * std::mem::size_of::<Segment>()
            + self.spans.capacity() * std::mem::size_of::<Span>()
            + self.blocks.iter().map(|b| b.capacity() * 4 + std::mem::size_of::<Vec<u32>>()).sum::<usize>()
    }
}

/// Lay out commits that are ordered children before parents.
pub fn layout(commits: &[CommitInfo]) -> Graph {
    layout_refs(&commits.iter().collect::<Vec<_>>())
}

/// Lay out only the commits at `rows` (ascending indices into `commits`), e.g. those
/// the first-parent line of HEAD. Parents outside the subset get no line.
pub fn layout_subset(commits: &[CommitInfo], rows: &[usize]) -> Graph {
    layout_refs(&rows.iter().map(|&i| &commits[i]).collect::<Vec<_>>())
}

/// Lane numbers are stored as `u16`; more lanes than that share the last one.
fn lane16(lane: usize) -> u16 {
    lane.min(usize::from(u16::MAX)) as u16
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

fn layout_refs(commits: &[&CommitInfo]) -> Graph {
    // lanes[i] = the commit that lane i is waiting for, and the row that started waiting.
    let mut lanes: Vec<Option<(ObjectId, u32)>> = Vec::new();
    let mut graph = Graph { rows: Vec::with_capacity(commits.len()), ..Graph::default() };
    let known: HashSet<ObjectId> = commits.iter().map(|c| c.id).collect();
    let mut waiting = Vec::new();
    let mut parents = Vec::new();

    for (row, &commit) in commits.iter().enumerate() {
        let row = row as u32;
        let own_start = graph.own.len() as u32;

        // Lanes that were waiting for this commit join at its dot. A lane passes
        // straight through every row between the one that opened it and this one.
        waiting.clear();
        waiting.extend(lanes.iter().enumerate().filter(|(_, l)| matches!(l, Some((id, _)) if *id == commit.id)).map(|(i, _)| i));
        let lane = match waiting.first() {
            Some(&first) => first,
            None => free_lane(&mut lanes),
        };
        for &i in &waiting {
            if let Some((_, opened)) = lanes[i].take()
                && opened + 1 < row
            {
                graph.spans.push(Span { lane: lane16(i), start: opened + 1, end: row });
            }
            graph.own.push(Segment {
                from_lane: lane16(i),
                from_y: Y::Top,
                to_lane: lane16(lane),
                to_y: Y::Center,
                color_lane: lane16(i),
            });
        }

        // Parents that are not in the loaded history (e.g. a shallow clone) get no line.
        parents.clear();
        parents.extend(commit.parents.iter().copied().filter(|p| known.contains(p)));
        if let Some((&first, rest)) = parents.split_first() {
            lanes[lane] = Some((first, row));
            let l = lane16(lane);
            graph.own.push(Segment { from_lane: l, from_y: Y::Center, to_lane: l, to_y: Y::Bottom, color_lane: l });
            for &parent in rest {
                let target = match lanes.iter().position(|w| matches!(w, Some((id, _)) if *id == parent)) {
                    Some(existing) => existing,
                    None => {
                        let new_lane = free_lane(&mut lanes);
                        lanes[new_lane] = Some((parent, row));
                        new_lane
                    }
                };
                let t = lane16(target);
                graph.own.push(Segment { from_lane: l, from_y: Y::Center, to_lane: t, to_y: Y::Bottom, color_lane: t });
            }
        }

        let width = lanes.len().max(lane + 1);
        graph.max_width = graph.max_width.max(width);
        while matches!(lanes.last(), Some(None)) {
            lanes.pop();
        }
        graph.rows.push(RowInfo { lane: lane16(lane), own_start });
    }

    // Lanes still open at the end (their commit is not in the list) pass through to the bottom.
    let end = commits.len() as u32;
    for (i, l) in lanes.iter().enumerate() {
        if let Some((_, opened)) = l
            && opened + 1 < end
        {
            graph.spans.push(Span { lane: lane16(i), start: opened + 1, end });
        }
    }

    graph.blocks = vec![Vec::new(); commits.len().div_ceil(BLOCK)];
    for (s, span) in graph.spans.iter().enumerate() {
        for block in &mut graph.blocks[span.start as usize / BLOCK..=(span.end as usize - 1) / BLOCK] {
            block.push(s as u32);
        }
    }
    graph.blocks.iter_mut().for_each(|b| b.shrink_to_fit());
    graph.own.shrink_to_fit();
    graph.spans.shrink_to_fit();
    graph
}

fn free_lane(lanes: &mut Vec<Option<(ObjectId, u32)>>) -> usize {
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
            author_name: String::new(),
            time_seconds: 0,
            time_offset: 0,
        }
    }

    #[test]
    fn linear_history_stays_in_lane_zero() {
        let rows: Vec<GraphRow> = layout(&[commit(3, &[2]), commit(2, &[1]), commit(1, &[])]).rows().collect();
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
        let head = layout_subset(&commits, &line);
        assert!(head.rows().all(|r| r.lane == 0) && head.max_width() == 1);

        // The subset layout matches laying out those commits alone.
        let rows: Vec<GraphRow> = layout_subset(&commits, &[1, 2, 3, 4]).rows().collect();
        assert_eq!(rows.iter().map(|r| r.lane).collect::<Vec<_>>(), vec![0, 0, 1, 0]);
    }

    /// A segment as a sortable tuple: from lane, from y, to lane, to y, colour lane.
    type Key = (u16, u8, u16, u8, u16);

    /// The layout before spans: every segment stored in its row.
    fn reference_layout(commits: &[CommitInfo]) -> Vec<Vec<Key>> {
        let key = |s: Segment| (s.from_lane, s.from_y as u8, s.to_lane, s.to_y as u8, s.color_lane);
        let known: HashSet<ObjectId> = commits.iter().map(|c| c.id).collect();
        let mut lanes: Vec<Option<ObjectId>> = Vec::new();
        let free = |lanes: &mut Vec<Option<ObjectId>>| match lanes.iter().position(Option::is_none) {
            Some(i) => i,
            None => {
                lanes.push(None);
                lanes.len() - 1
            }
        };
        let mut rows = Vec::new();
        for commit in commits {
            let mut segs = Vec::new();
            let waiting: Vec<usize> = (0..lanes.len()).filter(|&i| lanes[i] == Some(commit.id)).collect();
            let lane = waiting.first().copied().unwrap_or_else(|| free(&mut lanes));
            for &i in &waiting {
                segs.push(key(Segment { from_lane: i as u16, from_y: Y::Top, to_lane: lane as u16, to_y: Y::Center, color_lane: i as u16 }));
                lanes[i] = None;
            }
            for (i, waits) in lanes.iter().enumerate() {
                if waits.is_some() && i != lane {
                    segs.push(key(Segment { from_lane: i as u16, from_y: Y::Top, to_lane: i as u16, to_y: Y::Bottom, color_lane: i as u16 }));
                }
            }
            let parents: Vec<ObjectId> = commit.parents.iter().copied().filter(|p| known.contains(p)).collect();
            if let Some((&first, rest)) = parents.split_first() {
                lanes[lane] = Some(first);
                let l = lane as u16;
                segs.push(key(Segment { from_lane: l, from_y: Y::Center, to_lane: l, to_y: Y::Bottom, color_lane: l }));
                for &p in rest {
                    let t = match lanes.iter().position(|x| *x == Some(p)) {
                        Some(t) => t,
                        None => {
                            let t = free(&mut lanes);
                            lanes[t] = Some(p);
                            t
                        }
                    };
                    segs.push(key(Segment { from_lane: l, from_y: Y::Center, to_lane: t as u16, to_y: Y::Bottom, color_lane: t as u16 }));
                }
            }
            while matches!(lanes.last(), Some(None)) {
                lanes.pop();
            }
            segs.sort_unstable();
            rows.push(segs);
        }
        rows
    }

    #[test]
    fn spans_give_the_same_rows_as_storing_every_segment() {
        let big_id = |n: u32| {
            let mut bytes = [0u8; 20];
            bytes[..4].copy_from_slice(&n.to_be_bytes());
            bytes[19] = 1;
            ObjectId::from_bytes_or_panic(&bytes)
        };
        // A history of 3,000 commits, newest first, with many branches and merges:
        // each commit's parents are older commits picked by a simple PRNG.
        let n = 3000u32;
        let mut seed = 12345u64;
        let mut next = |m: u32| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) % u64::from(m)) as u32
        };
        let commits: Vec<CommitInfo> = (0..n)
            .map(|i| {
                let older = n - 1 - i;
                let mut parents = Vec::new();
                if older > 0 {
                    parents.push(big_id(i + 1 + next(older.min(200))));
                    if next(5) == 0 {
                        parents.push(big_id(i + 1 + next(older)));
                    }
                }
                // A missing parent (as in a shallow clone) every so often.
                if next(50) == 0 {
                    parents.push(big_id(n + 7));
                }
                CommitInfo { id: big_id(i), parents, ..commit(0, &[]) }
            })
            .collect();

        let graph = layout(&commits);
        let expected = reference_layout(&commits);
        assert!(graph.max_width() > 10, "the test history should have many lanes");
        for (i, want) in expected.iter().enumerate() {
            let mut got: Vec<_> = graph
                .row(i)
                .segments
                .iter()
                .map(|s| (s.from_lane, s.from_y as u8, s.to_lane, s.to_y as u8, s.color_lane))
                .collect();
            got.sort_unstable();
            assert_eq!(&got, want, "row {i}");
        }
    }

    #[test]
    fn dots_have_no_lines() {
        let graph = Graph::dots(BLOCK + 1);
        assert_eq!((graph.len(), graph.max_width()), (BLOCK + 1, 1));
        assert!(graph.rows().all(|r| r.lane == 0 && r.segments.is_empty()));
        assert_eq!(Graph::dots(0).len(), 0);
    }

    #[test]
    fn merge_opens_and_closes_a_second_lane() {
        // 4 merges 3 and 2; both come from 1.
        let rows: Vec<GraphRow> = layout(&[commit(4, &[3, 2]), commit(3, &[1]), commit(2, &[1]), commit(1, &[])]).rows().collect();
        assert_eq!(rows.iter().map(|r| r.lane).collect::<Vec<_>>(), vec![0, 0, 1, 0]);
        // Both lanes join at commit 1.
        let joins = rows[3].segments.iter().filter(|s| s.to_lane == 0 && s.to_y == Y::Center).count();
        assert_eq!(joins, 2);
    }
}
