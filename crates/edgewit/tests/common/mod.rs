//! Fixtures shared by the integration tests.

use axum_test::TestServer;
use rstest::fixture;

/// `edgewit::app()` served in-process.
#[fixture]
pub fn server() -> TestServer {
    TestServer::new(edgewit::app())
}
