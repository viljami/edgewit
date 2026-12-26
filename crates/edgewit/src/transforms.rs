//! Index transforms (ADR 0321): `_plugins/_transform`, as the index management plugin of OpenSearch answers it. What a
//! transform is and which documents it makes is `edgewit-transform`; here are the API ([`api`]), the file of the
//! transforms ([`store`]), what they read ([`source`]), one run ([`run`]) and the job that starts the runs ([`job`]).

pub mod api;
pub mod job;
pub mod listed;
mod run;
mod source;
pub mod store;

use std::{
    collections::HashSet,
    sync::{Arc, Mutex, OnceLock, PoisonError, Weak},
};

use axum::{Router, http::Method};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{documented, state::AppState};

/// The start of the paths.
pub const PATH: &str = "/_plugins/_transform";

/// What the node keeps for its transforms between requests and runs.
#[derive(Debug, Default)]
pub struct Transforms {
    /// Held while the transforms are read and replaced.
    file: Mutex<()>,
    /// The API that transforms read and write with: of the whole cluster, without sign-in. The job owns it.
    api: OnceLock<Weak<Router>>,
    /// The transforms that are running here.
    running: Mutex<HashSet<String>>,
}

/// Keeps a transform from being started a second time while it runs.
struct Running {
    transforms: Arc<Transforms>,
    id: String,
}

impl Transforms {
    /// Marks the transform `id` as running until the result is dropped; `None` when it runs already.
    fn run(self: &Arc<Self>, id: &str) -> Option<Running> {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        running.insert(id.to_owned()).then(|| Running {
            transforms: Arc::clone(self),
            id: id.to_owned(),
        })
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let running = self.transforms.running.lock();
        running
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
    }
}

/// The routes.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(
            &[Method::GET, Method::PUT, Method::POST],
            routes!(listed::list, api::put_without_id, api::preview_at_root),
        ))
        .routes(documented(&[Method::POST], routes!(api::preview)))
        .routes(documented(
            &[Method::GET, Method::PUT, Method::DELETE],
            routes!(listed::get, api::put, api::delete),
        ))
        .routes(documented(&[Method::POST], routes!(api::start)))
        .routes(documented(&[Method::POST], routes!(api::stop)))
        .routes(documented(&[Method::GET], routes!(listed::explain)))
}
