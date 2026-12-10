//! Edgewit core library: index lifecycle, durable writes, search and aggregations.

/// Crate version, shared by the server binary.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod catalog;
pub mod error;
pub mod render;
pub mod settings;
