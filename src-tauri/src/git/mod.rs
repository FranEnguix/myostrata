//! Safe access to the installed Git executable.
//!
//! Every Git process Myostrata starts is created by [`command::GitCommand`].
//! Do not spawn Git (or any other program) elsewhere.

pub mod batch;
pub mod command;
pub mod executable;
pub mod object_id;
pub mod repo_path;

pub use batch::{ObjectContent, ObjectInfo, ObjectKind, ObjectReader};
pub use command::{GitCommand, GitOutput, GitRuntime};
pub use object_id::{ObjectFormat, ObjectId};
pub use repo_path::RepoPath;

/// Splits NUL-terminated records, ignoring a trailing empty record.
pub fn split_nul(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split(|&b| b == 0)
        .filter(|record| !record.is_empty())
}

/// Splits newline-terminated text records, ignoring a trailing empty record.
pub fn split_lines(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes
        .split(|&b| b == b'\n')
        .filter(|record| !record.is_empty())
}
