/// A stored item.
pub struct Item {
    pub name: String,
    pub count: u32,
}

/// Something that can describe itself.
pub trait Describe {
    fn describe(&self) -> String;
}

pub struct Store {
    items: Vec<Item>,
}

impl Store {
    pub fn add(&mut self, item: Item) {
        self.items.push(item);
    }

    pub fn total(&self) -> u32 {
        self.items.iter().map(|item| item.count).sum()
    }
}

pub fn legacy_count(store: &Store) -> u32 {
    store.total()
}
