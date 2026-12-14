//! Pure data layer: no GTK in here, so it is fast to unit-test.

#[cfg(test)]
mod bench;
pub mod history;
pub mod links;
pub mod loader;
pub mod query;
pub mod stats;
pub mod store;
pub mod types;
pub mod writer;
