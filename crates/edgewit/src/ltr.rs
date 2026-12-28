//! Learning to rank (ADR 0347): `_ltr`, as OpenSearch's plugin answers it. What features, sets of them and models are is in
//! `edgewit-ltr`, and the queries that use them are in `edgewit-core`. Here are the stores that keep them ([`store`]), each
//! an index of its own, what is in them ([`elements`], [`sets`]), and the numbers ([`stats`]).
//!
//! A user needs permissions for `_ltr`, not for the index of a store. So these requests ask the cluster as the node does,
//! and `edgewit-security` checks them first.

pub mod elements;
pub mod sets;
pub mod stats;
pub mod store;

use std::sync::atomic::{AtomicU64, Ordering};

use axum::{
    body::Bytes,
    extract::{Query, State},
    http::{Method, Uri},
    response::{IntoResponse, Response},
    routing::any,
};
use edgewit_core::{error::IndexError, search::request};
use edgewit_ltr::element::TYPES;
use edgewit_security::action::percent_decode;
use serde_json::Value;
use utoipa::OpenApi;
use utoipa_axum::router::OpenApiRouter;

use crate::{
    error::{self, OpenSearchError},
    internal, params, render,
    sm_jobs::encode,
    state::AppState,
};

/// The queries that asked a store for something.
#[derive(Debug, Default)]
pub struct Counts {
    all: AtomicU64,
    failed: AtomicU64,
}

impl Counts {
    /// Counts a query, which `failed` or not.
    pub(crate) fn count(&self, failed: bool) {
        self.all.fetch_add(1, Ordering::Relaxed);
        self.failed.fetch_add(u64::from(failed), Ordering::Relaxed);
    }
}

/// These requests in the `OpenAPI` document.
#[derive(OpenApi)]
#[openapi(paths(
    store::list,
    store::create,
    store::delete,
    store::exists,
    elements::get,
    elements::create,
    elements::update,
    elements::delete,
    elements::list,
    sets::add,
    sets::add_found,
    sets::model,
    stats::clear,
    stats::caches,
    stats::all,
    stats::stat,
    stats::of_nodes,
    stats::of_nodes_stat
))]
struct Documented;

/// The routes. Each is there twice, with and without the name of a store, so [`answer`] takes them apart.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .merge(OpenApiRouter::with_openapi(Documented::openapi()))
        .route("/_ltr", any(answer))
        .route("/_ltr/{*rest}", any(answer))
        .route("/_plugins/_ltr/{*rest}", any(answer))
}

/// A request.
pub struct Ask {
    state: AppState,
    method: Method,
    uri: Uri,
    query: Vec<(String, String)>,
    body: Bytes,
    /// The name of the store, which is not that of its index. None for the default one.
    store: Option<String>,
}

type Answer = Result<Response, Response>;

impl Ask {
    /// Checks that the request has no parameter that is not in `allowed`, and says whether the answer is to be pretty.
    fn checked(&self, allowed: &[&str]) -> Result<bool, Response> {
        params::check(&self.uri, &self.query, allowed)?;
        render::is_pretty(&self.query)
    }

    fn param(&self, name: &str) -> Option<&str> {
        params::last(&self.query, name)
    }

    /// `routing`, to put after the `?` of a path.
    fn routing(&self) -> String {
        let routing = self.param("routing").map(encode);
        routing.map_or_else(String::new, |routing| format!("&routing={routing}"))
    }

    /// The body, if there is one.
    fn body(&self) -> Result<Option<Value>, OpenSearchError> {
        if request::body(&self.body)?.is_none() {
            return Ok(None);
        }
        let read = serde_json::from_slice(&self.body);
        let read = read.map_err(|err| IndexError::parse(format!("Failed to parse content: {err}")));
        Ok(Some(read?))
    }

    /// What the cluster answers to a request of the node itself, as it is.
    async fn pass(&self, method: Method, path: &str, pretty: bool) -> Answer {
        let api = self.state.node.api.get().map_err(OpenSearchError::from)?;
        let (status, value) = internal::answer(api, method, path, None)
            .await
            .map_err(OpenSearchError::from)?;
        Ok((status, render::json(&value, pretty)).into_response())
    }
}

const GET: &[Method] = &[Method::GET];
const POST: &[Method] = &[Method::POST];
const STORES: &[Method] = &[Method::GET, Method::PUT, Method::POST, Method::DELETE];
const ELEMENTS: &[Method] = &[
    Method::GET,
    Method::HEAD,
    Method::PUT,
    Method::POST,
    Method::DELETE,
];

async fn answer(
    State(state): State<AppState>,
    method: Method,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Answer {
    let path: Vec<String> = uri
        .path()
        .trim_matches('/')
        .split('/')
        .map(percent_decode)
        .collect();
    let path: Vec<&str> = path.iter().map(String::as_str).collect();
    let mut ask = Ask {
        state,
        method,
        uri: uri.clone(),
        query,
        body,
        store: None,
    };
    let path = match path.as_slice() {
        ["_plugins", "_ltr", "stats", rest @ ..] => {
            return stats::answer(&ask, None, rest).await;
        }
        ["_plugins", "_ltr", nodes, "stats", rest @ ..] => {
            return stats::answer(&ask, Some(nodes), rest).await;
        }
        ["_plugins", ..] => return Err(unknown(&ask)),
        [_, rest @ ..] => rest,
        [] => &[],
    };
    let path = match path {
        [name, rest @ ..] if !name.starts_with('_') => {
            ask.store = Some((*name).to_owned());
            rest
        }
        path => path,
    };
    store::check(&ask)?;
    let kind = |name: &str| {
        let kind = name.strip_prefix('_');
        kind.and_then(|name| TYPES.into_iter().find(|kind| *kind == name))
    };
    let method = ask.method.as_str();
    match (method, path) {
        ("GET", []) if ask.store.is_none() => store::list(&ask).await,
        ("GET", []) if ask.store.is_some() => store::exists(&ask),
        ("PUT", []) => store::create(&ask).await,
        ("POST", []) => Err(refuse("Updating a feature store is not yet supported.")),
        ("DELETE", []) => store::delete(&ask).await,
        (_, []) => Err(only(STORES, &ask)),
        ("POST", ["_clearcache"]) => stats::clear(&ask),
        (_, ["_clearcache"]) => Err(only(POST, &ask)),
        ("GET", ["_cachestats"]) if ask.store.is_none() => stats::caches(&ask),
        (_, ["_cachestats"]) if ask.store.is_none() => Err(only(GET, &ask)),
        (method, [name, rest @ ..]) => {
            let Some(kind) = kind(name) else {
                return Err(unknown(&ask));
            };
            match (method, kind, rest) {
                ("GET", _, []) => elements::list(&ask, kind).await,
                (_, _, []) => Err(only(GET, &ask)),
                ("GET" | "HEAD", _, [name]) => elements::get(&ask, kind, name).await,
                ("PUT", _, [name]) => elements::create(&ask, kind, name).await,
                ("POST", _, [name]) => elements::update(&ask, kind, name).await,
                ("DELETE", _, [name]) => elements::delete(&ask, kind, name).await,
                (_, _, [_]) => Err(only(ELEMENTS, &ask)),
                ("POST", "featureset", [name, "_addfeatures"]) => sets::add(&ask, name).await,
                ("POST", "featureset", [name, "_addfeatures", query]) => {
                    sets::add_found(&ask, name, query).await
                }
                ("POST", "featureset", [name, "_createmodel"]) => sets::model(&ask, name).await,
                (
                    _,
                    "featureset",
                    [_, "_addfeatures" | "_createmodel"] | [_, "_addfeatures", _],
                ) => Err(only(POST, &ask)),
                _ => Err(unknown(&ask)),
            }
        }
    }
}

fn refuse(reason: impl Into<String>) -> Response {
    OpenSearchError::illegal_argument(reason).into()
}

fn only(allowed: &[Method], ask: &Ask) -> Response {
    error::method_not_allowed(allowed, &ask.method, &ask.uri)
}

fn unknown(ask: &Ask) -> Response {
    error::no_handler_sync(&ask.method, &ask.uri).into()
}
