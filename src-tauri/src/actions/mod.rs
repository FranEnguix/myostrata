//! Explicit actions that change the repository, kept apart from passive
//! reading. Each runs only on the user's request, after checks that it cannot
//! lose work, and never runs a program the repository's configuration names.

pub mod filters;
pub mod switch;
