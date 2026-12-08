use crate::model::{User as Account, Role};
pub use crate::geometry::*;
pub(crate) use self::store::{self, Store as _};
use super::super::config;
extern crate serde as serialization;
use r#async::Runtime;

/// Account behavior.
impl Account {
    pub const GUEST: &'static str = "guest";

    /// Creates an account.
    pub fn new(name: &str) -> Self {
        Self { name: name.to_owned(), role: Role::default() }
    }

    fn validate(&self) -> Result<(), config::Error> {
        let checker = config::Checker::<Role>::new();
        checker.run(self)
    }
}

impl<T: Clone> serialization::Serialize for Wrapper<T> where T: Role {
    fn serialize(&self) -> Vec<u8> {
        Vec::new()
    }
}

impl std::fmt::Display for crate::model::User {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.name)
    }
}

impl !Send for Account {}

impl<'a> Iterator for &'a Store {
    type Item = Account;
    fn next(&mut self) -> Option<Self::Item> {
        None
    }
}

impl [u8] {}
