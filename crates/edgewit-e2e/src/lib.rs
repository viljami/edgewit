//! Shared helpers for end-to-end tests.
//!
//! Test binaries:
//! - `tests/compat.rs`: OpenSearch-compatible behavior. CI runs it against Edgewit AND real OpenSearch.
//! - `tests/edgewit.rs`: Edgewit-only behavior (durability, security, config). Runs against Edgewit only.

/// Base URL of the server under test, from `EDGEWIT_URL` (default `http://localhost:9200`).
#[must_use]
pub fn base_url() -> String {
    std::env::var("EDGEWIT_URL").unwrap_or_else(|_| "http://localhost:9200".to_owned())
}

/// The OpenSearch version Edgewit is compatible with, from `OPENSEARCH_VERSION` (set by CI and `make`).
/// `GET /` must report exactly this as `version.number`, on Edgewit and on the oracle.
///
/// # Panics
/// If `OPENSEARCH_VERSION` is not set.
#[must_use]
pub fn opensearch_version() -> String {
    std::env::var("OPENSEARCH_VERSION")
        .expect("OPENSEARCH_VERSION must be set (CI and make set it)")
}

/// The Edgewit image that config tests start their own containers from, from `EDGEWIT_IMAGE`
/// (`edgewit:ci` in CI, `edgewit:local` in `make e2e`).
///
/// # Panics
/// If `EDGEWIT_IMAGE` is not set.
#[must_use]
pub fn edgewit_image() -> String {
    std::env::var("EDGEWIT_IMAGE").expect("EDGEWIT_IMAGE must be set (CI and make set it)")
}

/// The image of the release before this one, which the upgrade test starts from: `EDGEWIT_PREVIOUS_IMAGE`, or the
/// newest published release. A release is published only after its own CI passed, so `latest` is still the one before.
#[must_use]
pub fn previous_image() -> String {
    std::env::var("EDGEWIT_PREVIOUS_IMAGE")
        .unwrap_or_else(|_| "ghcr.io/viljami/edgewit:latest".to_owned())
}

/// A free port for a server that takes some time to start. It is below the ports that systems give to connections, one of
/// which could take it before the server does.
///
/// # Panics
///
/// When none is free.
#[must_use]
pub fn free_port() -> u16 {
    let first = 20_000 + std::process::id() % 10_000;
    let mut ports = (first..32_000).filter_map(|port| u16::try_from(port).ok());
    let free = |port: &u16| std::net::TcpListener::bind(("0.0.0.0", *port)).is_ok();
    ports.find(free).expect("a free port")
}
