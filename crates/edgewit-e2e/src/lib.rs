//! Shared helpers for end-to-end tests.
//!
//! Test binaries:
//! - `tests/compat.rs`: OpenSearch-compatible behavior. CI runs it against Edgewit AND real OpenSearch.
//! - `tests/edgewit.rs`: Edgewit-only behavior (durability, auth, config). Runs against Edgewit only.

/// Base URL of the server under test, from `EDGEWIT_URL` (default `http://localhost:9200`).
#[must_use]
pub fn base_url() -> String {
    std::env::var("EDGEWIT_URL").unwrap_or_else(|_| "http://localhost:9200".to_owned())
}
