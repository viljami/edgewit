//! Shared helpers for end-to-end tests.
//!
//! Test binaries:
//! - `tests/compat.rs`: OpenSearch-compatible behavior. CI runs it against Edgewit AND real OpenSearch.
//! - `tests/edgewit.rs`: Edgewit-only behavior (durability, security, config). Runs against Edgewit only.

use std::{process::Command, thread::sleep, time::Duration};

use reqwest::Client;

/// Base URL of the server under test, from `EDGEWIT_URL` (default `http://localhost:9200`).
#[must_use]
pub fn base_url() -> String {
    std::env::var("EDGEWIT_URL").unwrap_or_else(|_| "http://localhost:9200".to_owned())
}

/// How long a request may take. A server that never answers fails the test that asked, by its name. Without this, one
/// such request holds the CI job for hours, and a release waits for its image.
const TIMEOUT: Duration = Duration::from_mins(2);

thread_local! {
    static CLIENT: Client = Client::builder()
        .timeout(TIMEOUT)
        .build()
        .expect("an HTTP client");
}

/// The HTTP client of this thread, which is that of one test. It reuses its connections: thousands of tests that opened
/// one for each request would run out of ports, as Linux keeps a closed connection's port for a minute.
#[must_use]
pub fn client() -> Client {
    CLIENT.with(Client::clone)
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

/// Pulls `image` unless Docker has it, and tries again when the registry fails: Docker Hub answers a 502 now and then,
/// and one of those would fail the whole run. When every try fails, the `docker run` that follows says why.
pub fn pull(image: &str) {
    let docker = |args: &[&str]| {
        let output = Command::new("docker").args(args).output();
        output.is_ok_and(|output| output.status.success())
    };
    if docker(&["image", "inspect", image]) {
        return;
    }
    for wait in [5, 15, 30, 60] {
        if docker(&["pull", "--quiet", image]) {
            return;
        }
        sleep(Duration::from_secs(wait));
    }
}
