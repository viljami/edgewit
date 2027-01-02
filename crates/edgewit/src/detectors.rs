//! Anomaly detection (ADR 0346): `_plugins/_anomaly_detection`, as OpenSearch's plugin answers it. What a detector is,
//! searches and says is `edgewit-detector`; here are the API ([`api`], [`jobs`], [`validate`], [`preview`], [`listed`],
//! [`results`], [`profile`], [`stats`]), the file of the detectors ([`store`]), their requests to the cluster ([`access`]), the job
//! that starts what is due ([`job`]), one detector that watches documents come in ([`live`]) and one that looks at old
//! ones ([`past`]).

pub(crate) mod access;
pub mod advise;
pub mod api;
mod check;
pub mod job;
pub mod jobs;
mod learning;
pub mod listed;
mod live;
mod past;
pub mod preview;
pub mod profile;
pub mod results;
pub mod stats;
pub mod store;
mod trial;
pub mod validate;
pub(crate) mod written;

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex, MutexGuard, PoisonError, atomic::AtomicUsize},
};

use axum::{
    Extension,
    extract::Query,
    http::{Method, Uri},
};
use edgewit_core::{error::IndexError, search::request};
use edgewit_detector::definition::Purpose;
use edgewit_security::user::User;
use serde_json::Value;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    documented, error::OpenSearchError, memory, node::Node, params, render, security::Caller,
    state::AppState,
};

/// The start of the paths.
pub const PATH: &str = "/_plugins/_anomaly_detection";
pub const FORECAST_PATH: &str = "/_plugins/_forecast";

pub(crate) type Params = Query<Vec<(String, String)>>;
pub(crate) type Who = Option<Extension<Caller>>;

/// What the node keeps for its detectors between requests and runs.
#[derive(Debug, Default)]
pub struct Detectors {
    /// Held while the detectors are read and replaced.
    file: Mutex<()>,
    /// What runs here, by the id of the detector, or of the task that looks at old documents.
    running: Mutex<HashSet<String>>,
    /// What the detectors that watch know, by their ids. Only the cluster manager has some.
    watches: Mutex<HashMap<String, Arc<tokio::sync::Mutex<live::Watch>>>>,
    counts: stats::Counts,
    /// The bytes that the models may take in memory, and those that they take.
    budget: usize,
    used: Arc<AtomicUsize>,
}

/// Keeps something from being started a second time while it runs.
struct Running {
    detectors: Arc<Detectors>,
    id: String,
}

pub(crate) fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The part of the node's memory that the models may take, as in OpenSearch.
const SHARE: &str = "10%";

/// The same on a system that does not say how much memory it has.
const BUDGET: u64 = 64 * 1024 * 1024;

impl Detectors {
    /// Those of a node that has not begun yet.
    #[must_use]
    pub fn new() -> Self {
        let share = memory::total().and_then(|total| memory::share(SHARE, total));
        Self {
            budget: usize::try_from(share.unwrap_or(BUDGET)).unwrap_or(usize::MAX),
            ..Self::default()
        }
    }

    /// Those of `node` that have this `purpose`.
    #[must_use]
    pub const fn of(node: &Node, purpose: Purpose) -> &Arc<Self> {
        match purpose {
            Purpose::Detect => &node.detectors,
            Purpose::Forecast => &node.forecasters,
        }
    }

    /// The start of the paths of those with this `purpose`.
    const fn path(purpose: Purpose) -> &'static str {
        match purpose {
            Purpose::Detect => PATH,
            Purpose::Forecast => FORECAST_PATH,
        }
    }

    /// Marks `id` as running until the result is dropped; `None` when it runs already.
    fn run(self: &Arc<Self>, id: &str) -> Option<Running> {
        held(&self.running).insert(id.to_owned()).then(|| Running {
            detectors: Arc::clone(self),
            id: id.to_owned(),
        })
    }

    /// What the detector `id` knows, which is nothing at first.
    fn watch(&self, id: &str) -> Arc<tokio::sync::Mutex<live::Watch>> {
        Arc::clone(held(&self.watches).entry(id.to_owned()).or_default())
    }

    /// Forgets what the detector `id` knows, or what all of them know.
    fn forget(&self, id: &str) {
        held(&self.watches).remove(id);
    }

    fn forget_all(&self) {
        held(&self.watches).clear();
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        held(&self.detectors.running).remove(&self.id);
    }
}

pub(crate) const GET: [Method; 1] = [Method::GET];
pub(crate) const POST: [Method; 1] = [Method::POST];
pub(crate) const READ: [Method; 2] = [Method::GET, Method::POST];
pub(crate) const ONE: [Method; 3] = [Method::GET, Method::PUT, Method::DELETE];

/// The routes.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(&POST, routes!(api::create)))
        .routes(documented(
            &READ,
            routes!(listed::search, listed::search_post),
        ))
        .routes(documented(&GET, routes!(listed::count)))
        .routes(documented(&GET, routes!(listed::matches)))
        .routes(documented(
            &READ,
            routes!(listed::tasks, listed::tasks_post),
        ))
        .routes(documented(
            &READ,
            routes!(results::search, results::search_post),
        ))
        .routes(documented(
            &READ,
            routes!(results::search_own, results::search_own_post),
        ))
        .routes(documented(&[Method::DELETE], routes!(results::delete)))
        .routes(documented(&READ, routes!(results::top, results::top_post)))
        .routes(documented(&POST, routes!(validate::validate)))
        .routes(documented(&POST, routes!(validate::validate_part)))
        .routes(documented(&POST, routes!(advise::suggest)))
        .routes(documented(&POST, routes!(preview::preview)))
        .routes(documented(&POST, routes!(preview::preview_stored)))
        .routes(documented(
            &ONE,
            routes!(api::get, api::update, api::delete),
        ))
        .routes(documented(&POST, routes!(jobs::start)))
        .routes(documented(&POST, routes!(jobs::stop)))
        .routes(documented(
            &READ,
            routes!(profile::profile, profile::profile_post),
        ))
        .routes(documented(
            &READ,
            routes!(profile::profile_part, profile::profile_part_post),
        ))
        .routes(documented(&GET, routes!(stats::stats)))
        .routes(documented(&GET, routes!(stats::stats_part)))
        .routes(documented(&GET, routes!(stats::stats_of)))
        .routes(documented(&GET, routes!(stats::stats_part_of)))
}

/// Checks that `query` has no parameter that is not in `allowed`, and says whether the answer is to be pretty.
pub(crate) fn checked(
    uri: &Uri,
    query: &[(String, String)],
    allowed: &[&str],
) -> Result<bool, axum::response::Response> {
    params::check(uri, query, allowed)?;
    render::is_pretty(query)
}

/// The body of a request, which has to be an object.
pub(crate) fn parse(body: &[u8]) -> Result<Value, OpenSearchError> {
    let node = request::body(body)?;
    let node = node.ok_or_else(|| IndexError::parse("request body is required"))?;
    if node.fields().is_none() {
        return Err(IndexError::of(
            edgewit_core::error::ErrorKind::ParsingException,
            format!(
                "Failed to parse object: expecting token of type [START_OBJECT] but found [{}]",
                node.token()
            ),
        )
        .into());
    }
    let read = serde_json::from_slice(body);
    Ok(read.map_err(|err| IndexError::parse(format!("Failed to parse content to map: {err}")))?)
}

/// The caller, as whom a detector searches. None when security is off.
pub(crate) fn user(node: &Node, caller: Who) -> Result<Option<User>, OpenSearchError> {
    if !node.forwarder.secured {
        return Ok(None);
    }
    let user = caller.map(|Extension(caller)| caller.0.user.clone());
    let missing = || OpenSearchError::security("a detector needs the user who writes it, sign in");
    user.map(Some).ok_or_else(missing)
}
