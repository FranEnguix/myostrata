use super::Repository;
use crate::model::User;

mod cache;

pub struct MemoryStore {
    users: Vec<User>,
    cache: cache::Cache,
}

impl Repository for MemoryStore {
    fn find(&self, id: u32) -> Option<User> {
        self.users.iter().find(|u| u.id == id).cloned()
    }
}
