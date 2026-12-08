use app_core::{Gone, MemoryStore, Repository, User};
use serde::Serialize;

mod absent;

#[derive(Serialize)]
struct Report {
    user: User,
    store: MemoryStore,
    missing: app_core::Missing,
    gone: Gone,
}

fn main() {
    let user = User::new(1, "ada");
    let _ = app_core::model::Role::Admin;
    println!("{user}");
}
