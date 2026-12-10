use crate::store::Store;

/// One line about the store.
pub fn overview_line(store: &Store) -> String {
    let total = store.total();
    let mut text = String::from("Total items: ");
    text.push_str(&total.to_string());
    text.push_str(" in stock");
    text
}
