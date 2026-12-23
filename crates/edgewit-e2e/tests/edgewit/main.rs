//! Edgewit-only end-to-end tests (durability, security, config).
//!
//! Snapshots here characterize Edgewit's own behavior that the tests already asserted before they used insta.

#[path = "../common/index.rs"]
mod index;
#[path = "../common/raw_http.rs"]
mod raw_http;
#[path = "../common/rejection.rs"]
mod rejection;
#[path = "../common/response.rs"]
mod response;

mod aggregation_pairs;
mod analysis;
mod budgets;
mod bulk;
mod cat;
mod cluster;
mod cluster_faults;
mod config;
mod container;
mod crash;
mod definitions;
mod delete;
mod documents;
mod durability;
mod errors;
mod forward;
mod health;
mod index_names;
mod indices;
mod ism;
mod limits;
mod mappings;
mod nesting;
mod node;
mod openapi;
mod overload;
mod params;
mod raw_http_helper;
mod reindex_remote;
mod retention;
mod rollups;
mod root;
mod search;
mod security;
mod server;
mod shutdown;
mod single;
mod upgrade;
