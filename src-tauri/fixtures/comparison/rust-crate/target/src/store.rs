/// A stored item.
pub struct Item {
    pub name: String,
    // Never negative: counts are unsigned.
    pub count: u32,
}

/// Something that describes itself in one line.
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

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// A labeled group of items.
pub struct Shelf {
    pub label: String,
    pub items: Vec<Item>,
}
