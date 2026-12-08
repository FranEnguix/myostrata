//! Commit DAG traversal and lane layout for the history panel.
//!
//! The whole reachable graph (IDs and parents only) is listed once per ref
//! generation with `rev-list --topo-order`; lanes are assigned in that order so
//! lane state is consistent across pages. Commit metadata is read per page.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use serde::Serialize;
use tokio_util::sync::CancellationToken;
use ts_rs::TS;

use crate::error::{AppError, AppResult, ErrorCode};
use crate::git::{split_lines, GitRuntime, ObjectId};

/// Number of lane colors; colors cycle and never imply shared identity.
pub const LANE_COLORS: u8 = 8;

/// One drawing instruction for a history row, in lane coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "type", rename_all = "camelCase")]
#[ts(export)]
pub enum Segment {
    /// A line passing vertically through the row.
    Pass { lane: u16, color: u8 },
    /// A line from the top of `from_lane` into this row's node.
    #[serde(rename_all = "camelCase")]
    In { from_lane: u16, color: u8 },
    /// A line from this row's node to the bottom of `to_lane`.
    #[serde(rename_all = "camelCase")]
    Out { to_lane: u16, color: u8 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphRow {
    pub id: ObjectId,
    pub parents: Vec<ObjectId>,
    pub lane: u16,
    pub color: u8,
    pub segments: Vec<Segment>,
    /// Number of lanes needed to draw this row.
    pub width: u16,
    /// The commit's parents were cut off by a shallow clone; it is not a root.
    pub shallow_boundary: bool,
}

#[derive(Debug, Clone, Default)]
pub struct HistoryGraph {
    pub rows: Vec<GraphRow>,
}

impl HistoryGraph {
    pub fn position(&self, id: &ObjectId) -> Option<usize> {
        self.rows.iter().position(|row| &row.id == id)
    }
}

#[derive(Clone)]
struct LaneSlot {
    expected: ObjectId,
    color: u8,
}

/// Assigns lanes to commits listed newest-first in topological order.
///
/// The first parent continues its child's lane; other parents join a lane that
/// already expects them or take the lowest free lane. Ties resolve by lane
/// index, so the layout is deterministic for a given input order.
pub fn assign_lanes(
    commits: Vec<(ObjectId, Vec<ObjectId>)>,
    shallow: &HashSet<ObjectId>,
) -> HistoryGraph {
    let mut lanes: Vec<Option<LaneSlot>> = Vec::new();
    let mut next_color: u32 = 0;
    let mut rows = Vec::with_capacity(commits.len());
    let mut take_color = || {
        let color = (next_color % u32::from(LANE_COLORS)) as u8;
        next_color = next_color.wrapping_add(1);
        color
    };

    for (id, parents) in commits {
        let mut segments = Vec::new();
        let mut expecting = Vec::new();
        for (index, slot) in lanes.iter().enumerate() {
            if let Some(slot) = slot {
                let lane = lane_u16(index);
                if slot.expected == id {
                    expecting.push(index);
                    segments.push(Segment::In {
                        from_lane: lane,
                        color: slot.color,
                    });
                } else {
                    segments.push(Segment::Pass {
                        lane,
                        color: slot.color,
                    });
                }
            }
        }
        let width_before = lanes.len();

        let (lane, color) = match expecting.first() {
            Some(&first) => {
                let color = lanes[first].as_ref().map_or(0, |s| s.color);
                (first, color)
            }
            None => (free_lane(&mut lanes), take_color()),
        };
        for &index in &expecting {
            lanes[index] = None;
        }

        if let Some(first_parent) = parents.first() {
            lanes[lane] = Some(LaneSlot {
                expected: first_parent.clone(),
                color,
            });
            segments.push(Segment::Out {
                to_lane: lane_u16(lane),
                color,
            });
        }
        for parent in parents.iter().skip(1) {
            let existing = lanes
                .iter()
                .position(|slot| slot.as_ref().is_some_and(|s| &s.expected == parent));
            let (target, target_color) = match existing {
                Some(index) => (index, lanes[index].as_ref().map_or(0, |s| s.color)),
                None => {
                    let index = free_lane(&mut lanes);
                    let new_color = take_color();
                    lanes[index] = Some(LaneSlot {
                        expected: parent.clone(),
                        color: new_color,
                    });
                    (index, new_color)
                }
            };
            segments.push(Segment::Out {
                to_lane: lane_u16(target),
                color: target_color,
            });
        }

        let width = width_before.max(lanes.len()).max(lane + 1);
        while matches!(lanes.last(), Some(None)) {
            lanes.pop();
        }
        rows.push(GraphRow {
            shallow_boundary: shallow.contains(&id),
            id,
            parents,
            lane: lane_u16(lane),
            color,
            segments,
            width: lane_u16(width),
        });
    }
    HistoryGraph { rows }
}

fn free_lane(lanes: &mut Vec<Option<LaneSlot>>) -> usize {
    match lanes.iter().position(Option::is_none) {
        Some(index) => index,
        None => {
            lanes.push(None);
            lanes.len() - 1
        }
    }
}

fn lane_u16(index: usize) -> u16 {
    u16::try_from(index).unwrap_or(u16::MAX)
}

/// Lists every commit reachable from `tips` with its parents, newest first in
/// topological order. The tips come from the generation's ref snapshot, so the
/// graph matches the refs shown.
pub async fn list_commits(
    runtime: &Arc<GitRuntime>,
    worktree_root: &Path,
    tips: &[ObjectId],
    cancel: CancellationToken,
) -> AppResult<Vec<(ObjectId, Vec<ObjectId>)>> {
    if tips.is_empty() {
        return Ok(Vec::new());
    }
    let stdin: Vec<u8> = tips
        .iter()
        .flat_map(|tip| format!("{tip}\n").into_bytes())
        .collect();
    let output = runtime
        .command(worktree_root)
        .args(["rev-list", "--topo-order", "--parents", "--stdin"])
        .stdin(stdin)
        .output_limit(512 * 1024 * 1024)
        .timeout(std::time::Duration::from_secs(600))
        .cancel_token(cancel)
        .run_success()
        .await?;
    let mut commits = Vec::new();
    for line in split_lines(&output) {
        let mut ids = line.split(|&b| b == b' ').map(ObjectId::parse_bytes);
        let id = ids.next().flatten().ok_or_else(|| {
            AppError::new(
                ErrorCode::GitCommandFailed,
                "Unexpected history output from Git.",
            )
        })?;
        let parents: Option<Vec<ObjectId>> = ids.collect();
        let parents = parents.ok_or_else(|| {
            AppError::new(
                ErrorCode::GitCommandFailed,
                "Unexpected history output from Git.",
            )
        })?;
        commits.push((id, parents));
    }
    Ok(commits)
}

/// Reads the shallow boundary list (`<common dir>/shallow`), if any.
pub fn read_shallow(common_dir: &Path) -> HashSet<ObjectId> {
    std::fs::read(common_dir.join("shallow"))
        .map(|bytes| {
            split_lines(&bytes)
                .filter_map(ObjectId::parse_bytes)
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> ObjectId {
        ObjectId::parse(&format!("{n:040x}")).unwrap()
    }

    fn graph(input: &[(u8, &[u8])]) -> HistoryGraph {
        let commits = input
            .iter()
            .map(|(c, ps)| (id(*c), ps.iter().map(|p| id(*p)).collect()))
            .collect();
        assign_lanes(commits, &HashSet::new())
    }

    #[test]
    fn linear_history_stays_in_lane_zero() {
        let g = graph(&[(3, &[2]), (2, &[1]), (1, &[])]);
        assert!(g.rows.iter().all(|r| r.lane == 0 && r.color == 0));
        assert_eq!(
            g.rows[2].segments,
            vec![Segment::In {
                from_lane: 0,
                color: 0
            }]
        );
    }

    #[test]
    fn merge_opens_and_closes_a_second_lane() {
        // 5 = merge(4, 3); 4 -> 2; 3 -> 2; 2 -> 1
        let g = graph(&[(5, &[4, 3]), (4, &[2]), (3, &[2]), (2, &[1]), (1, &[])]);
        assert_eq!(g.rows[0].lane, 0);
        assert!(g.rows[0].segments.contains(&Segment::Out {
            to_lane: 1,
            color: 1
        }));
        assert_eq!(g.rows[1].lane, 0);
        assert_eq!(g.rows[2].lane, 1);
        // Commit 2 is expected by both lanes: two lines converge into it.
        let ins = g.rows[3]
            .segments
            .iter()
            .filter(|s| matches!(s, Segment::In { .. }))
            .count();
        assert_eq!(ins, 2);
        assert_eq!(g.rows[3].lane, 0);
        assert_eq!(g.rows[4].width, 1);
    }

    #[test]
    fn independent_tips_get_free_lanes_deterministically() {
        let g1 = graph(&[(9, &[1]), (8, &[1]), (1, &[])]);
        let g2 = graph(&[(9, &[1]), (8, &[1]), (1, &[])]);
        assert_eq!(g1.rows, g2.rows);
        assert_eq!(g1.rows[0].lane, 0);
        assert_eq!(g1.rows[1].lane, 1);
        assert_ne!(g1.rows[0].color, g1.rows[1].color);
    }

    #[test]
    fn freed_lanes_are_reused() {
        // Two tips that end, then a third tip reuses lane 0 or 1.
        let g = graph(&[(7, &[]), (6, &[]), (5, &[])]);
        assert!(g.rows.iter().all(|r| r.lane == 0));
    }

    #[test]
    fn shallow_boundary_is_flagged() {
        let mut shallow = HashSet::new();
        shallow.insert(id(2));
        let g = assign_lanes(vec![(id(3), vec![id(2)]), (id(2), vec![])], &shallow);
        assert!(!g.rows[0].shallow_boundary);
        assert!(g.rows[1].shallow_boundary);
    }
}
