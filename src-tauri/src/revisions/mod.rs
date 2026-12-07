//! Git revisions: endpoints, A/B selection, refs, commits and the history DAG.

pub mod commit;
pub mod endpoint;
pub mod history;
pub mod refs;

pub use endpoint::{EffectivePair, Endpoint, Selection};
pub use refs::{HeadState, RefEntry, RefKind, RefSnapshot};

#[cfg(test)]
mod tests;
