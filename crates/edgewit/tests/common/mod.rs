//! Fixtures shared by the integration tests.

use std::{ops::Deref, sync::Arc};

use axum_test::TestServer;
use edgewit_core::{catalog::Catalog, engine::Engine};
use rstest::fixture;
use tempfile::TempDir;

/// `edgewit::app(engine)` served in-process and recovered, with its data in a temp dir that lives as long as the
/// server.
pub struct AppServer {
    server: TestServer,
    _data_dir: TempDir,
}

impl Deref for AppServer {
    type Target = TestServer;

    fn deref(&self) -> &TestServer {
        &self.server
    }
}

#[fixture]
pub fn server() -> AppServer {
    let data_dir = tempfile::tempdir().expect("create temp data_dir");
    let catalog = Catalog::open(data_dir.path()).expect("open catalog in temp data_dir");
    let engine = Engine::new(Arc::new(catalog), data_dir.path(), 15 << 20);
    engine.recover().expect("recover the empty data_dir");
    AppServer {
        server: TestServer::new(edgewit::app(Arc::new(engine))),
        _data_dir: data_dir,
    }
}
