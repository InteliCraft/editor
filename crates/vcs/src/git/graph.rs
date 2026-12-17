//! The log graph: a lane for every line of history, laid out row by row as
//! commits arrive newest first, with the edges each row paints.
//!
//! Colors follow IntelliJ's `GraphColorManagerImpl`: a commit takes the
//! color id (`name.hashCode()`) of the first branch, in the branch layout
//! order (`GitRefManager.GitBranchLayoutComparator`: `origin/main`, remote
//! branches, `main`, local branches, tags), whose history holds it. An
//! edge takes the color of the commit above it; commits no branch reaches
//! the index of their fragment.

use std::collections::HashMap;

use super::model::{Commit, CommitId, RefLabel};

/// Where an edge end sits vertically in a row.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RowPoint {
    Top,
    Center,
    Bottom,
}

/// A line segment of a row, from one lane at one height to another.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Segment {
    from_lane: usize,
    from: RowPoint,
    to_lane: usize,
    to: RowPoint,
    color: i32,
}

impl Segment {
    pub fn from_lane(&self) -> usize {
        self.from_lane
    }

    pub fn from(&self) -> RowPoint {
        self.from
    }

    pub fn to_lane(&self) -> usize {
        self.to_lane
    }

    pub fn to(&self) -> RowPoint {
        self.to
    }

    /// The color id; see [`GraphRow::node_color`].
    pub fn color(&self) -> i32 {
        self.color
    }
}

/// What one log row paints: the commit's node and the lines through it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphRow {
    node_lane: usize,
    node_color: i32,
    segments: Vec<Segment>,
    width: usize,
}

impl GraphRow {
    /// The lane of the commit's circle.
    pub fn node_lane(&self) -> usize {
        self.node_lane
    }

    /// The color id of the node: a value for IntelliJ's
    /// `DefaultColorGenerator`.
    pub fn node_color(&self) -> i32 {
        self.node_color
    }

    pub fn segments(&self) -> &[Segment] {
        &self.segments
    }

    /// How many lanes wide the row is.
    pub fn width(&self) -> usize {
        self.width
    }
}

#[derive(Clone, Debug)]
struct Lane {
    expects: CommitId,
    color: i32,
}

/// The branch a commit is colored by: its place in the layout order, then
/// its name.
type Owner = (u8, String);

/// Where `label` comes in the branch layout order, if it is a branch or a
/// tag.
fn owner_of(label: &RefLabel) -> Option<Owner> {
    let (rank, name) = match label {
        RefLabel::RemoteBranch(name) if name == "origin/main" || name == "origin/master" => {
            (0, name)
        }
        RefLabel::RemoteBranch(name) => (1, name),
        RefLabel::LocalBranch(name) if name == "main" || name == "master" => (2, name),
        RefLabel::LocalBranch(name) => (3, name),
        RefLabel::Tag(name) => (4, name),
        RefLabel::Head => return None,
    };
    Some((rank, name.clone()))
}

/// Java's `String.hashCode`, which IntelliJ colors a branch line by.
pub fn java_hash(text: &str) -> i32 {
    text.encode_utf16().fold(0i32, |hash, unit| {
        hash.wrapping_mul(31).wrapping_add(unit as i32)
    })
}

/// Lays out the graph incrementally: feed pages of commits in log order
/// (children before parents) and read the rows back.
#[derive(Clone, Debug, Default)]
pub struct GraphBuilder {
    lanes: Vec<Option<Lane>>,
    next_fragment: i32,
    rows: Vec<GraphRow>,
    /// The best branch known to reach each commit not laid out yet: the
    /// best of its children's.
    owners: HashMap<CommitId, Owner>,
}

impl GraphBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// The rows laid out so far, one per commit pushed.
    pub fn rows(&self) -> &[GraphRow] {
        &self.rows
    }

    fn fresh_color(&mut self) -> i32 {
        self.next_fragment += 1;
        self.next_fragment
    }

    fn free_lane(&mut self) -> usize {
        match self.lanes.iter().position(Option::is_none) {
            Some(ix) => ix,
            None => {
                self.lanes.push(None);
                self.lanes.len() - 1
            }
        }
    }

    /// Lays out the next commit. `labels` are the refs pointing at it,
    /// whose first branch names a new line's color.
    pub fn push(&mut self, commit: &Commit, labels: &[RefLabel]) {
        let before: Vec<Option<(usize, i32)>> = self
            .lanes
            .iter()
            .enumerate()
            .map(|(ix, lane)| lane.as_ref().map(|lane| (ix, lane.color)))
            .collect();
        let incoming: Vec<usize> = self
            .lanes
            .iter()
            .enumerate()
            .filter(|(_, lane)| {
                lane.as_ref()
                    .is_some_and(|lane| &lane.expects == commit.id())
            })
            .map(|(ix, _)| ix)
            .collect();
        let mut segments = Vec::new();
        // The best of the commit's own refs and the branches its children
        // came from.
        let owner = labels
            .iter()
            .filter_map(owner_of)
            .chain(self.owners.remove(commit.id()))
            .min();
        for parent in commit.parents() {
            if let Some(owner) = &owner {
                let known = self
                    .owners
                    .entry(parent.clone())
                    .or_insert_with(|| owner.clone());
                if *owner < *known {
                    *known = owner.clone();
                }
            }
        }
        let owner_color = owner.as_ref().map(|(_, name)| java_hash(name));
        let (node_lane, node_color) = match incoming.first() {
            Some(&lane) => (
                lane,
                owner_color
                    .unwrap_or_else(|| self.lanes[lane].as_ref().map_or(0, |lane| lane.color)),
            ),
            None => {
                let color = owner_color.unwrap_or_else(|| self.fresh_color());
                let lane = self.free_lane();
                (lane, color)
            }
        };
        for &lane in &incoming {
            let color = self.lanes[lane]
                .as_ref()
                .map_or(node_color, |lane| lane.color);
            segments.push(Segment {
                from_lane: lane,
                from: RowPoint::Top,
                to_lane: node_lane,
                to: RowPoint::Center,
                color,
            });
            self.lanes[lane] = None;
        }
        // Lines that pass this row by.
        for (ix, lane) in before.iter().enumerate() {
            if let Some((_, color)) = lane
                && !incoming.contains(&ix)
            {
                segments.push(Segment {
                    from_lane: ix,
                    from: RowPoint::Top,
                    to_lane: ix,
                    to: RowPoint::Bottom,
                    color: *color,
                });
            }
        }
        for (parent_ix, parent) in commit.parents().iter().enumerate() {
            let existing = self
                .lanes
                .iter()
                .position(|lane| lane.as_ref().is_some_and(|lane| &lane.expects == parent));
            let (lane, color) = match existing {
                Some(lane) => (lane, self.lanes[lane].as_ref().map_or(0, |lane| lane.color)),
                None => {
                    let (lane, color) = if parent_ix == 0 {
                        (node_lane, node_color)
                    } else if owner_color.is_some() {
                        (self.free_lane_except(node_lane), node_color)
                    } else {
                        (self.free_lane_except(node_lane), self.fresh_color())
                    };
                    self.lanes[lane] = Some(Lane {
                        expects: parent.clone(),
                        color,
                    });
                    (lane, color)
                }
            };
            segments.push(Segment {
                from_lane: node_lane,
                from: RowPoint::Center,
                to_lane: lane,
                to: RowPoint::Bottom,
                color: if parent_ix == 0 { node_color } else { color },
            });
        }
        while matches!(self.lanes.last(), Some(None)) {
            self.lanes.pop();
        }
        let width = segments
            .iter()
            .map(|segment| segment.from_lane.max(segment.to_lane) + 1)
            .chain([node_lane + 1])
            .max()
            .unwrap_or(1);
        self.rows.push(GraphRow {
            node_lane,
            node_color,
            segments,
            width,
        });
    }

    fn free_lane_except(&mut self, taken: usize) -> usize {
        match self
            .lanes
            .iter()
            .enumerate()
            .position(|(ix, lane)| lane.is_none() && ix != taken)
        {
            Some(ix) => ix,
            None => {
                self.lanes.push(None);
                self.lanes.len() - 1
            }
        }
    }
}

/// Lays out `commits` in one go.
pub fn layout(commits: &[Commit], labels: &HashMap<CommitId, Vec<RefLabel>>) -> Vec<GraphRow> {
    let mut builder = GraphBuilder::new();
    for commit in commits {
        builder.push(
            commit,
            labels.get(commit.id()).map_or(&[][..], Vec::as_slice),
        );
    }
    builder.rows
}
