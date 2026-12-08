//! Reading branches, remote-tracking branches, tags and HEAD for one worktree.

use std::path::Path;
use std::sync::Arc;

use serde::Serialize;
use ts_rs::TS;

use super::endpoint::is_valid_ref_name;
use crate::error::AppResult;
use crate::git::{split_lines, GitRuntime, ObjectId, ObjectInfo, ObjectKind, ObjectReader};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum RefKind {
    LocalBranch,
    RemoteBranch,
    Tag,
}

/// Ahead/behind relation to a configured upstream, computed from local data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "state", rename_all = "camelCase")]
#[ts(export)]
pub enum UpstreamStatus {
    /// No upstream configured.
    None,
    /// Upstream configured but its remote-tracking ref does not exist locally.
    #[serde(rename_all = "camelCase")]
    Gone { upstream: String },
    #[serde(rename_all = "camelCase")]
    Tracking {
        upstream: String,
        ahead: u32,
        behind: u32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RefEntry {
    pub kind: RefKind,
    /// Full reference name; the identity of a ref endpoint.
    pub ref_name: String,
    /// Display name (`main`, `origin/main`, `v1.0`).
    pub short_name: String,
    /// Commit the ref resolves to, if it resolves to a commit.
    #[ts(optional = nullable)]
    pub commit: Option<ObjectId>,
    /// Why the ref cannot be used as a comparison endpoint, if it cannot.
    #[ts(optional = nullable)]
    pub unsupported_reason: Option<String>,
    pub upstream: UpstreamStatus,
    /// Whether this branch is checked out in some worktree (this one or another).
    pub checked_out: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(tag = "state", rename_all = "camelCase")]
#[ts(export)]
pub enum HeadState {
    /// HEAD names a branch. `commit` is `None` while the branch is unborn.
    #[serde(rename_all = "camelCase")]
    Branch {
        ref_name: String,
        #[ts(optional = nullable)]
        commit: Option<ObjectId>,
    },
    Detached {
        commit: ObjectId,
    },
}

impl HeadState {
    pub fn commit(&self) -> Option<&ObjectId> {
        match self {
            Self::Branch { commit, .. } => commit.as_ref(),
            Self::Detached { commit } => Some(commit),
        }
    }
}

/// Ref and HEAD resolution captured at one moment, shared by a generation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RefSnapshot {
    pub head: HeadState,
    pub refs: Vec<RefEntry>,
}

impl RefSnapshot {
    pub fn find(&self, ref_name: &str) -> Option<&RefEntry> {
        self.refs.iter().find(|entry| entry.ref_name == ref_name)
    }

    /// Unique commits referenced by refs and HEAD, in a stable order.
    pub fn tip_commits(&self) -> Vec<ObjectId> {
        let mut tips: Vec<ObjectId> = self.head.commit().into_iter().cloned().collect();
        tips.extend(self.refs.iter().filter_map(|r| r.commit.clone()));
        let mut seen = std::collections::HashSet::new();
        tips.retain(|id| seen.insert(id.clone()));
        tips
    }
}

const FIELD_COUNT: usize = 8;
const FORMAT: &str = "--format=%(refname)%00%(objectname)%00%(objecttype)%00%(*objectname)%00%(*objecttype)%00%(upstream)%00%(upstream:track,nobracket)%00%(worktreepath)";

/// Reads all branches, remote-tracking branches and tags plus HEAD.
pub async fn read_refs(
    runtime: &Arc<GitRuntime>,
    worktree_root: &Path,
    reader: &ObjectReader,
) -> AppResult<RefSnapshot> {
    let head = read_head(runtime, worktree_root, reader).await?;
    let output = runtime
        .command(worktree_root)
        .args([
            "for-each-ref",
            FORMAT,
            "refs/heads",
            "refs/remotes",
            "refs/tags",
        ])
        .run_success()
        .await?;

    let mut refs = Vec::new();
    for record in split_lines(&output) {
        let fields: Vec<&[u8]> = record.split(|&b| b == 0).collect();
        if fields.len() != FIELD_COUNT {
            continue;
        }
        let Ok(ref_name) = std::str::from_utf8(fields[0]) else {
            continue;
        };
        let Some(kind) = ref_kind(ref_name) else {
            continue;
        };
        // Symbolic remote HEADs (refs/remotes/origin/HEAD) are aliases, not points.
        if kind == RefKind::RemoteBranch && ref_name.ends_with("/HEAD") {
            continue;
        }
        let object = ObjectId::parse_bytes(fields[1]);
        let object_type = fields[2];
        let peeled = ObjectId::parse_bytes(fields[3]);
        let peeled_type = fields[4];

        let mut unsupported_reason = None;
        let commit = if !is_valid_ref_name(ref_name) {
            unsupported_reason = Some("The reference name is not supported.".to_owned());
            None
        } else {
            match (object_type, peeled_type) {
                (b"commit", _) => object,
                (b"tag", b"commit") => peeled,
                (b"tag", b"tag") => peel_nested_tag(reader, object.as_ref()).await,
                _ => None,
            }
        };
        if commit.is_none() && unsupported_reason.is_none() {
            unsupported_reason = Some("The reference does not point to a commit.".to_owned());
        }

        let upstream_name = String::from_utf8_lossy(fields[5]).into_owned();
        let track = String::from_utf8_lossy(fields[6]).into_owned();
        refs.push(RefEntry {
            kind,
            short_name: short_name(ref_name, kind),
            ref_name: ref_name.to_owned(),
            commit,
            unsupported_reason,
            upstream: parse_upstream(&upstream_name, &track),
            checked_out: !fields[7].is_empty(),
        });
    }
    Ok(RefSnapshot { head, refs })
}

async fn peel_nested_tag(reader: &ObjectReader, tag: Option<&ObjectId>) -> Option<ObjectId> {
    let tag = tag?;
    match reader.info(&format!("{tag}^{{}}")).await.ok()? {
        ObjectInfo::Found {
            id,
            kind: ObjectKind::Commit,
            ..
        } => Some(id),
        _ => None,
    }
}

async fn read_head(
    runtime: &Arc<GitRuntime>,
    worktree_root: &Path,
    reader: &ObjectReader,
) -> AppResult<HeadState> {
    let symbolic = runtime
        .command(worktree_root)
        .args(["symbolic-ref", "-q", "HEAD"])
        .run()
        .await?;
    let commit = match reader.info("HEAD^{commit}").await? {
        ObjectInfo::Found { id, .. } => Some(id),
        ObjectInfo::Missing => None,
    };
    if symbolic.success() {
        let ref_name = String::from_utf8_lossy(&symbolic.stdout).trim().to_owned();
        return Ok(HeadState::Branch { ref_name, commit });
    }
    match commit {
        Some(commit) => Ok(HeadState::Detached { commit }),
        // Neither symbolic nor resolvable: treat as an unborn default branch.
        None => Ok(HeadState::Branch {
            ref_name: String::new(),
            commit: None,
        }),
    }
}

fn ref_kind(ref_name: &str) -> Option<RefKind> {
    if ref_name.starts_with("refs/heads/") {
        Some(RefKind::LocalBranch)
    } else if ref_name.starts_with("refs/remotes/") {
        Some(RefKind::RemoteBranch)
    } else if ref_name.starts_with("refs/tags/") {
        Some(RefKind::Tag)
    } else {
        None
    }
}

fn short_name(ref_name: &str, kind: RefKind) -> String {
    let prefix = match kind {
        RefKind::LocalBranch => "refs/heads/",
        RefKind::RemoteBranch => "refs/remotes/",
        RefKind::Tag => "refs/tags/",
    };
    ref_name.strip_prefix(prefix).unwrap_or(ref_name).to_owned()
}

/// Parses `%(upstream:track,nobracket)`: `ahead 2, behind 1`, `gone` or empty.
fn parse_upstream(upstream: &str, track: &str) -> UpstreamStatus {
    if upstream.is_empty() {
        return UpstreamStatus::None;
    }
    if track.trim() == "gone" {
        return UpstreamStatus::Gone {
            upstream: upstream.to_owned(),
        };
    }
    let mut ahead = 0;
    let mut behind = 0;
    for part in track.split(',') {
        let mut words = part.split_whitespace();
        match (
            words.next(),
            words.next().and_then(|n| n.parse::<u32>().ok()),
        ) {
            (Some("ahead"), Some(n)) => ahead = n,
            (Some("behind"), Some(n)) => behind = n,
            _ => {}
        }
    }
    UpstreamStatus::Tracking {
        upstream: upstream.to_owned(),
        ahead,
        behind,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_upstream_tracking() {
        assert_eq!(parse_upstream("", ""), UpstreamStatus::None);
        assert_eq!(
            parse_upstream("refs/remotes/origin/main", "gone"),
            UpstreamStatus::Gone {
                upstream: "refs/remotes/origin/main".into()
            }
        );
        assert_eq!(
            parse_upstream("refs/remotes/origin/main", "ahead 2, behind 13"),
            UpstreamStatus::Tracking {
                upstream: "refs/remotes/origin/main".into(),
                ahead: 2,
                behind: 13
            }
        );
        assert_eq!(
            parse_upstream("refs/remotes/origin/main", ""),
            UpstreamStatus::Tracking {
                upstream: "refs/remotes/origin/main".into(),
                ahead: 0,
                behind: 0
            }
        );
    }

    #[test]
    fn short_names_strip_namespace() {
        assert_eq!(
            short_name("refs/remotes/origin/main", RefKind::RemoteBranch),
            "origin/main"
        );
        assert_eq!(short_name("refs/tags/v1", RefKind::Tag), "v1");
    }
}
