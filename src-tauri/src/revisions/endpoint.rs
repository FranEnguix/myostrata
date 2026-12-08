//! Typed comparison endpoints and the A/B selection state machine.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::error::{AppError, AppResult};
use crate::git::ObjectId;

/// A selectable point in a repository.
///
/// Equality is canonical identity: commits compare by full object ID, refs by
/// full reference name. Two different refs at the same commit are different
/// endpoints (they compare as equal content, not as the same point).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
#[ts(export)]
pub enum Endpoint {
    Commit {
        id: ObjectId,
    },
    #[serde(rename_all = "camelCase")]
    LocalBranch {
        ref_name: String,
    },
    #[serde(rename_all = "camelCase")]
    RemoteBranch {
        ref_name: String,
    },
    #[serde(rename_all = "camelCase")]
    Tag {
        ref_name: String,
    },
    Head,
    /// The staging area.
    Index,
    WorkingTree,
}

impl Endpoint {
    /// Whether the endpoint follows repository changes (refs, HEAD, index and
    /// working tree) rather than naming a fixed commit.
    pub fn is_live(&self) -> bool {
        !matches!(self, Self::Commit { .. })
    }

    /// Validates the endpoint's shape. Reference names must use the namespace
    /// matching their kind and be well-formed, because they are later embedded
    /// in object specifications such as `<ref>^{commit}`.
    pub fn validate(&self) -> AppResult<()> {
        let (name, prefix) = match self {
            Self::LocalBranch { ref_name } => (ref_name, "refs/heads/"),
            Self::RemoteBranch { ref_name } => (ref_name, "refs/remotes/"),
            Self::Tag { ref_name } => (ref_name, "refs/tags/"),
            Self::Commit { .. } | Self::Head | Self::Index | Self::WorkingTree => return Ok(()),
        };
        if name.starts_with(prefix) && is_valid_ref_name(name) {
            Ok(())
        } else {
            Err(AppError::invalid_argument("Invalid reference name."))
        }
    }
}

/// Conservative subset of `git check-ref-format` rules. Names failing it are
/// never used in Git invocations.
pub fn is_valid_ref_name(name: &str) -> bool {
    if !name.starts_with("refs/") || name.ends_with('/') || name.ends_with('.') {
        return false;
    }
    if name.contains("..") || name.contains("@{") || name.contains("//") {
        return false;
    }
    if name.bytes().any(|b| {
        b < 0x20 || b == 0x7f || matches!(b, b' ' | b'~' | b'^' | b':' | b'?' | b'*' | b'[' | b'\\')
    }) {
        return false;
    }
    name.split('/').all(|component| {
        !component.is_empty() && !component.starts_with('.') && !component.ends_with(".lock")
    })
}

/// Requested A/B endpoints. Hover and component selection never change these.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Selection {
    pub a: Endpoint,
    pub b: Endpoint,
}

/// The ordered pair actually compared, derived from a [`Selection`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct EffectivePair {
    pub base: Endpoint,
    pub target: Endpoint,
    /// True when A and B were the same point and the comparison therefore
    /// became `A → Working tree` (shown as a hint in the header).
    pub same_point: bool,
}

impl Default for Selection {
    fn default() -> Self {
        Self {
            a: Endpoint::Head,
            b: Endpoint::WorkingTree,
        }
    }
}

impl Selection {
    /// Primary click: replaces A only.
    pub fn select_a(&mut self, endpoint: Endpoint) {
        self.a = endpoint;
    }

    /// Secondary click: replaces B only.
    pub fn select_b(&mut self, endpoint: Endpoint) {
        self.b = endpoint;
    }

    /// Restores `HEAD → Working tree`.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The effective comparison: exact A → B, except that choosing the same
    /// point twice compares that point to the working tree.
    pub fn effective(&self) -> EffectivePair {
        if self.a == self.b {
            EffectivePair {
                base: self.a.clone(),
                target: Endpoint::WorkingTree,
                same_point: self.a != Endpoint::WorkingTree,
            }
        } else {
            EffectivePair {
                base: self.a.clone(),
                target: self.b.clone(),
                same_point: false,
            }
        }
    }

    /// Inverts the comparison by assigning the reversed *effective* pair to A/B.
    pub fn swap(&mut self) {
        let effective = self.effective();
        self.a = effective.target;
        self.b = effective.base;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn branch(name: &str) -> Endpoint {
        Endpoint::LocalBranch {
            ref_name: format!("refs/heads/{name}"),
        }
    }

    fn commit(fill: char) -> Endpoint {
        Endpoint::Commit {
            id: ObjectId::parse(&fill.to_string().repeat(40)).unwrap(),
        }
    }

    #[test]
    fn default_is_head_to_working_tree() {
        let selection = Selection::default();
        let effective = selection.effective();
        assert_eq!(effective.base, Endpoint::Head);
        assert_eq!(effective.target, Endpoint::WorkingTree);
        assert!(!effective.same_point);
    }

    #[test]
    fn primary_and_secondary_replace_only_their_side() {
        let mut selection = Selection::default();
        selection.select_a(branch("main"));
        selection.select_b(branch("feature"));
        selection.select_a(commit('a'));
        assert_eq!(selection.b, branch("feature"));
        selection.select_a(commit('b'));
        assert_eq!(selection.b, branch("feature"));
        assert_eq!(selection.a, commit('b'));
    }

    #[test]
    fn same_point_compares_to_working_tree() {
        let mut selection = Selection::default();
        selection.select_a(branch("main"));
        selection.select_b(branch("main"));
        let effective = selection.effective();
        assert_eq!(effective.base, branch("main"));
        assert_eq!(effective.target, Endpoint::WorkingTree);
        assert!(effective.same_point);

        selection.select_a(Endpoint::Index);
        selection.select_b(Endpoint::Index);
        assert_eq!(selection.effective().target, Endpoint::WorkingTree);

        selection.select_a(Endpoint::Head);
        selection.select_b(Endpoint::Head);
        assert_eq!(selection.effective().target, Endpoint::WorkingTree);
    }

    #[test]
    fn working_tree_to_itself_is_a_self_comparison() {
        let mut selection = Selection::default();
        selection.select_a(Endpoint::WorkingTree);
        let effective = selection.effective();
        assert_eq!(effective.base, Endpoint::WorkingTree);
        assert_eq!(effective.target, Endpoint::WorkingTree);
        assert!(!effective.same_point);
        selection.swap();
        assert_eq!(selection.a, Endpoint::WorkingTree);
        assert_eq!(selection.b, Endpoint::WorkingTree);
    }

    #[test]
    fn different_refs_are_distinct_points() {
        let mut selection = Selection::default();
        selection.select_a(branch("main"));
        selection.select_b(branch("feature"));
        assert_eq!(selection.effective().target, branch("feature"));
        selection.select_b(commit('a'));
        assert_eq!(selection.effective().target, commit('a'));
    }

    #[test]
    fn swap_reverses_the_effective_pair() {
        let mut selection = Selection {
            a: branch("main"),
            b: Endpoint::WorkingTree,
        };
        selection.swap();
        assert_eq!(selection.a, Endpoint::WorkingTree);
        assert_eq!(selection.b, branch("main"));

        let mut same = Selection {
            a: branch("main"),
            b: branch("main"),
        };
        same.swap();
        assert_eq!(same.a, Endpoint::WorkingTree);
        assert_eq!(same.b, branch("main"));
    }

    #[test]
    fn reset_restores_default_pair() {
        let mut selection = Selection {
            a: commit('c'),
            b: branch("x"),
        };
        selection.reset();
        assert_eq!(selection, Selection::default());
    }

    #[test]
    fn validates_reference_names() {
        assert!(branch("feature/x").validate().is_ok());
        for bad in [
            "refs/heads/a..b",
            "refs/heads/a b",
            "refs/heads/x^{tree}",
            "refs/heads/.hidden",
            "refs/heads/x.lock",
            "refs/heads/",
            "refs/heads/a@{1}",
            "refs/tags/v1",
        ] {
            let endpoint = Endpoint::LocalBranch {
                ref_name: bad.to_owned(),
            };
            assert!(endpoint.validate().is_err(), "{bad}");
        }
        let tag = Endpoint::Tag {
            ref_name: "refs/tags/v1.0".into(),
        };
        assert!(tag.validate().is_ok());
    }

    #[test]
    fn serializes_as_tagged_union() {
        let json = serde_json::to_string(&branch("main")).unwrap();
        assert_eq!(
            json,
            r#"{"kind":"localBranch","refName":"refs/heads/main"}"#
        );
        let parsed: Endpoint = serde_json::from_str(r#"{"kind":"workingTree"}"#).unwrap();
        assert_eq!(parsed, Endpoint::WorkingTree);
    }
}
