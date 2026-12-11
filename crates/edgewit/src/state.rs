//! The router's state: the document engine, and through it the catalog (ADR 0005, 0006). Index handlers take
//! `State<Arc<Catalog>>`, document handlers `State<Arc<Engine>>`.

use std::sync::Arc;

use axum::extract::FromRef;
use edgewit_core::{catalog::Catalog, engine::Engine};

#[derive(Debug, Clone)]
pub struct AppState {
    pub engine: Arc<Engine>,
}

impl FromRef<AppState> for Arc<Engine> {
    fn from_ref(state: &AppState) -> Self {
        Arc::clone(&state.engine)
    }
}

impl FromRef<AppState> for Arc<Catalog> {
    fn from_ref(state: &AppState) -> Self {
        Arc::clone(state.engine.catalog())
    }
}
