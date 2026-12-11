//! Edgewit-only end-to-end tests (durability, auth, config).
//!
//! Snapshots here characterize Edgewit's own behavior that the tests already asserted before they used insta.

#[path = "../common/index.rs"]
mod index;
#[path = "../common/rejection.rs"]
mod rejection;
#[path = "../common/response.rs"]
mod response;
#[path = "../common/snapshot.rs"]
mod snapshot;

mod cat;
mod config;
mod container;
mod delete;
mod durability;
mod errors;
mod health;
mod indices;
mod mappings;
mod openapi;
mod params;
mod root;
mod shutdown;
