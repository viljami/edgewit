//! Edgewit core library: index lifecycle, durable writes, search and aggregations.

/// Crate version, shared by the server binary.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod aggs;
pub mod alias;
pub mod analysis;
pub mod atomic_file;
pub mod bulk;
pub mod catalog;
pub mod create_body;
pub mod date_format;
pub mod date_math;
pub mod date_render;
pub mod definitions;
pub mod delete_by_query;
pub mod document;
pub mod engine;
pub mod error;
pub mod field_caps;
pub mod fields;
pub mod geo;
pub mod id;
pub mod index_stats;
pub mod ingest;
pub mod ip;
pub mod ism;
pub mod json_tree;
pub mod mapping;
pub mod name;
pub mod ppl;
pub mod progress;
pub mod reindex;
pub mod render;
pub mod restrict;
pub mod rollover;
pub mod rollup;
pub mod routing;
pub mod search;
pub mod settings;
pub mod shard;
pub mod snapshot;
pub mod sql;
pub mod store;
pub mod template;
pub mod units;
pub mod update;
pub mod wal;
