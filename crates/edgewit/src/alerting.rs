//! Monitors and alerts (ADR 0195): `_plugins/_alerting`, as the plugin of OpenSearch answers it. What a monitor is and
//! what a run of it makes of its alerts is `edgewit-alerting`; here are the API of the monitors ([`monitors`]) and the
//! alerts ([`alerts`]), the file of the monitors ([`store`]), the indices of the alerts ([`kept`]) and the runs
//! ([`run`]).

pub mod alerts;
pub(crate) mod kept;
pub mod monitors;
pub mod run;
pub mod store;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock, PoisonError, Weak},
};

use axum::{Router, http::Method};
use edgewit_core::error::IndexError;
use serde_json::Value;
use tokio::sync::Mutex as AsyncMutex;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{documented, error::OpenSearchError, state::AppState};

/// The start of the paths.
pub const PATH: &str = "/_plugins/_alerting";

type Params = Vec<(String, String)>;

/// What the node keeps for its monitors between requests and runs.
#[derive(Debug, Default)]
pub struct Alerting {
    /// Held while the monitors are read and replaced.
    file: Mutex<()>,
    /// The API that monitors search and that keeps their alerts: of the whole cluster, without sign-in. The job owns it.
    api: OnceLock<Weak<Router>>,
    /// One for each monitor that ran, so that two runs, or a run and somebody who acknowledges, do not change the same
    /// alerts at once.
    busy: Mutex<HashMap<String, Arc<AsyncMutex<()>>>>,
    /// When each monitor last ran.
    ran: Mutex<HashMap<String, i64>>,
}

impl Alerting {
    /// The API that the job works with.
    ///
    /// # Errors
    ///
    /// The job has not started yet, or has ended.
    fn api(&self) -> Result<Arc<Router>, OpenSearchError> {
        let api = self.api.get().and_then(Weak::upgrade);
        api.ok_or_else(|| OpenSearchError::illegal_argument("alerting is not ready on this node"))
    }

    /// What to lock while the alerts of the monitor `id` change.
    fn busy(&self, id: &str) -> Arc<AsyncMutex<()>> {
        let mut busy = self.busy.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(busy.entry(id.to_owned()).or_default())
    }

    /// Notes that the monitor `id` ran at `now`.
    fn has_run(&self, id: &str, now: i64) {
        let mut ran = self.ran.lock().unwrap_or_else(PoisonError::into_inner);
        ran.insert(id.to_owned(), now);
    }

    /// Forgets the monitors that are not in `known`.
    fn forget(&self, known: &store::Monitors) {
        let is_known = |id: &String| known.monitors.contains_key(id);
        let mut busy = self.busy.lock().unwrap_or_else(PoisonError::into_inner);
        busy.retain(|id, _| is_known(id));
        let mut ran = self.ran.lock().unwrap_or_else(PoisonError::into_inner);
        ran.retain(|id, _| is_known(id));
    }
}

/// The routes.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(&[Method::POST], routes!(monitors::create)))
        .routes(documented(
            &[Method::GET, Method::PUT, Method::DELETE],
            routes!(monitors::get, monitors::update, monitors::delete),
        ))
        .routes(documented(
            &[Method::GET, Method::POST],
            routes!(monitors::search, monitors::search_post),
        ))
        .routes(documented(&[Method::POST], routes!(monitors::execute)))
        .routes(documented(&[Method::POST], routes!(monitors::try_out)))
        .routes(documented(&[Method::GET], routes!(alerts::list)))
        .routes(documented(&[Method::POST], routes!(alerts::acknowledge)))
        .routes(documented(&[Method::GET], routes!(alerts::stats)))
}

/// The JSON of a request's body.
fn parse(body: &[u8]) -> Result<Value, OpenSearchError> {
    if body.is_empty() {
        return Err(IndexError::parse("request body is required").into());
    }
    serde_json::from_slice(body)
        .map_err(|err| IndexError::parse(format!("Failed to parse the request body: {err}")).into())
}
