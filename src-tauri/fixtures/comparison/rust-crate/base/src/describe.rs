use crate::store::{Describe, Item};

impl Describe for Item {
    fn describe(&self) -> String {
        format!("{} x{}", self.name, self.count)
    }
}
