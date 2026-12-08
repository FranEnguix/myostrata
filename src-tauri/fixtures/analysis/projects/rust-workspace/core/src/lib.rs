//! Domain model and storage.

pub mod model;
mod store;

pub use model::User;
pub use store::MemoryStore;

/// Finds users by identifier.
pub trait Repository {
    fn find(&self, id: u32) -> Option<User>;
}
