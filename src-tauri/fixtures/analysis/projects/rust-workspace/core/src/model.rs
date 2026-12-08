use std::fmt;

#[derive(Clone, Debug)]
pub struct User {
    pub id: u32,
    pub name: String,
    pub role: Role,
}

#[derive(Clone, Copy, Debug)]
pub enum Role {
    Admin,
    Member,
}

impl User {
    pub fn new(id: u32, name: &str) -> Self {
        Self { id, name: name.to_owned(), role: Role::Member }
    }
}

impl fmt::Display for User {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.name)
    }
}
