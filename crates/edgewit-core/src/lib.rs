//! Edgewit core library: index lifecycle, durable writes, search and aggregations.

/// Crate version, shared by the server binary.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod catalog;
pub mod create_body;
pub mod error;
pub mod mapping;
pub mod name;
pub mod render;
pub mod settings;
