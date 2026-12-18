//! Edgewit-only end-to-end tests (durability, auth, config).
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

mod auth;
mod bulk;
mod cat;
mod config;
mod container;
mod crash;
mod definitions;
mod delete;
mod documents;
mod durability;
mod errors;
mod health;
mod index_names;
mod indices;
mod ism;
mod limits;
mod mappings;
mod node;
mod openapi;
mod params;
mod raw_http_helper;
mod retention;
mod rollups;
mod root;
mod search;
mod security;
mod shutdown;
