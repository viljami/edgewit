//! Edgewit-only end-to-end tests (durability, auth, config).
//!
//! Snapshots here characterize Edgewit's own behavior that the tests already asserted before they used insta.

#[path = "../common/response.rs"]
mod response;
#[path = "../common/snapshot.rs"]
mod snapshot;

mod config;
mod container;
mod errors;
mod health;
mod openapi;
mod root;
mod shutdown;
