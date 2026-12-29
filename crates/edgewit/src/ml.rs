//! Connectors and models (ADR 0340, 0342): `_plugins/_ml`, as the ML Commons plugin of OpenSearch answers it. What they are
//! and what a model server is asked is `edgewit-ml`; here are the API ([`connectors`], [`models`], [`groups`], [`controllers`],
//! [`tasks`], [`predict`]), the conversations ([`memory`]), the agents ([`agents`]) and
//! their memory ([`containers`]), the questions of pipelines ([`asked`]), the file ([`store`]), the cluster settings ([`settings`]), the calls ([`send`]), the
//! models that run inside Edgewit ([`local`]), and how all of them are doing ([`stats`], [`profile`]). Algorithms learn from rows in [`train`].

pub mod agents;
pub(crate) mod asked;
pub mod connectors;
pub mod containers;
pub mod controllers;
pub mod execute;
pub mod groups;
mod limits;
pub mod local;
pub mod memory;
pub mod models;
mod narrow;
pub mod predict;
pub mod profile;
pub mod send;
pub mod settings;
pub mod stats;
pub mod store;
pub mod stream;
pub mod tasks;
pub mod train;

use std::sync::{Arc, Mutex};

use axum::{
    body::Bytes,
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::error::IndexError;
use edgewit_find::{Entry, Finder, table::Table};
use edgewit_ml::{connector::Connector, stats::Counts};
use serde_json::{Value, json};
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    config, documented, error::OpenSearchError, notifications::connect, params, render,
    state::AppState,
};

type Params = Vec<(String, String)>;

/// What calling models needs of the node.
#[derive(Debug, Default)]
pub struct Ml {
    connections: connect::Connector,
    /// Held while the file is read and replaced.
    file: Mutex<()>,
    trusted: settings::Trusted,
    local: local::Local,
    /// What this node did with models.
    pub(crate) counts: Counts,
    /// How often this node still lets them be called.
    pub(crate) limits: limits::Limits,
    /// Held while memories that have run out are removed.
    pub(crate) sweeping: Arc<tokio::sync::Mutex<()>>,
}

impl Ml {
    /// What `config` describes.
    ///
    /// # Errors
    ///
    /// The authorities of `ca_file` cannot be read.
    pub fn new(config: &config::ml::Ml) -> Result<Self, String> {
        let connections =
            connect::Connector::of("ml", &config.host_deny_list, config.ca_file.as_ref())?;
        Ok(Self {
            connections,
            local: local::Local::new(config),
            ..Self::default()
        })
    }
}

const SEARCHED: [Method; 2] = [Method::GET, Method::POST];
const ONE: [Method; 3] = [Method::GET, Method::PUT, Method::DELETE];

/// The routes.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    router
        .routes(documented(&[Method::POST], routes!(connectors::create)))
        .routes(documented(
            &SEARCHED,
            routes!(connectors::search, connectors::search_post),
        ))
        .routes(documented(
            &ONE,
            routes!(connectors::get, connectors::update, connectors::delete),
        ))
        .routes(documented(&[Method::POST], routes!(models::register)))
        .routes(documented(
            &SEARCHED,
            routes!(models::search, models::search_post),
        ))
        .routes(documented(&[Method::POST], routes!(models::undeploy_many)))
        .routes(documented(
            &ONE,
            routes!(models::get, models::update, models::delete),
        ))
        .routes(documented(&[Method::POST], routes!(models::deploy)))
        .routes(documented(&[Method::POST], routes!(models::undeploy)))
        .routes(documented(&[Method::POST], routes!(predict::model)))
        .routes(documented(&[Method::POST], routes!(stream::model)))
        .routes(documented(&[Method::POST], routes!(predict::algorithm)))
        .routes(documented(&[Method::POST], routes!(train::train)))
        .routes(documented(&[Method::POST], routes!(train::train_predict)))
        .routes(documented(&[Method::POST], routes!(execute::execute)))
        .routes(documented(&[Method::POST], routes!(groups::register)))
        .routes(documented(
            &SEARCHED,
            routes!(groups::search, groups::search_post),
        ))
        .routes(documented(
            &ONE,
            routes!(groups::get, groups::update, groups::delete),
        ))
        .routes(documented(
            &SEARCHED,
            routes!(tasks::search, tasks::search_post),
        ))
        .routes(documented(
            &[Method::GET, Method::DELETE],
            routes!(tasks::get, tasks::delete),
        ))
        .merge(old_routes())
        .merge(chunk_routes())
        .routes(documented(
            &[Method::GET, Method::POST, Method::PUT, Method::DELETE],
            routes!(
                controllers::get,
                controllers::create,
                controllers::update,
                controllers::delete
            ),
        ))
        .merge(watching_routes())
        .merge(memory_routes())
        .merge(agents::routes())
        .merge(containers::routes())
}

/// The routes that still have their first names.
fn old_routes() -> OpenApiRouter<AppState> {
    use models::old;
    OpenApiRouter::new()
        .routes(documented(&[Method::POST], routes!(old::upload)))
        .routes(documented(&[Method::POST], routes!(old::load)))
        .routes(documented(&[Method::POST], routes!(old::unload)))
        .routes(documented(&[Method::POST], routes!(old::unload_many)))
}

/// The routes for models that come in chunks.
fn chunk_routes() -> OpenApiRouter<AppState> {
    use models::chunks;
    OpenApiRouter::new()
        .routes(documented(&[Method::POST], routes!(chunks::meta)))
        .routes(documented(&[Method::POST], routes!(chunks::old_meta)))
        .routes(documented(&[Method::POST], routes!(chunks::chunk)))
        .routes(documented(&[Method::POST], routes!(chunks::old_chunk)))
}

/// The routes that say how the models are doing.
fn watching_routes() -> OpenApiRouter<AppState> {
    const GET: [Method; 1] = [Method::GET];
    OpenApiRouter::new()
        .routes(documented(&GET, routes!(stats::all)))
        .routes(documented(&GET, routes!(stats::some)))
        .routes(documented(&GET, routes!(stats::of_nodes)))
        .routes(documented(&GET, routes!(stats::some_of_nodes)))
        .routes(documented(&GET, routes!(profile::all)))
        .routes(documented(&GET, routes!(profile::models)))
        .routes(documented(&GET, routes!(profile::some_models)))
        .routes(documented(&GET, routes!(profile::tasks)))
        .routes(documented(&GET, routes!(profile::some_tasks)))
}

/// The routes of the conversations.
fn memory_routes() -> OpenApiRouter<AppState> {
    use memory::{conversations, messages};
    OpenApiRouter::new()
        .routes(documented(
            &SEARCHED,
            routes!(conversations::list, conversations::create),
        ))
        .routes(documented(
            &SEARCHED,
            routes!(conversations::search, conversations::search_post),
        ))
        .routes(documented(
            &ONE,
            routes!(
                conversations::get,
                conversations::update,
                conversations::delete
            ),
        ))
        .routes(documented(
            &SEARCHED,
            routes!(messages::list, messages::create),
        ))
        .routes(documented(
            &SEARCHED,
            routes!(messages::search, messages::search_post),
        ))
        .routes(documented(
            &[Method::GET, Method::PUT],
            routes!(messages::get, messages::update),
        ))
        .routes(documented(&[Method::GET], routes!(messages::traces)))
}

/// The JSON of a request's body; `missing` says what an empty one lacks.
fn parse(body: &[u8], missing: &str) -> Result<Value, OpenSearchError> {
    if body.is_empty() {
        return Err(IndexError::parse(missing).into());
    }
    serde_json::from_slice(body)
        .map_err(|err| IndexError::parse(format!("Failed to parse the request body: {err}")).into())
}

/// What a request of `query` may ask for, and whether its answer is pretty.
pub(crate) fn checked(uri: &Uri, query: &Params, known: &[&str]) -> Result<bool, Response> {
    params::check(uri, query, known)?;
    render::is_pretty(query)
}

/// What is searched: the documents of one kind, with the index that OpenSearch has for them.
struct Searched<'a, T> {
    what: &'static str,
    index: &'static str,
    table: &'a Table<T>,
    show: fn(&T) -> Value,
}

/// Answers a search over the documents of one kind.
fn search<T>(
    body: &Bytes,
    searched: &Searched<T>,
    pretty: bool,
) -> Result<Response, OpenSearchError> {
    let entries: Vec<Entry> = searched
        .table
        .iter()
        .map(|(id, document)| Entry {
            id: id.clone(),
            source: (searched.show)(document),
        })
        .collect();
    let finder = Finder {
        what: searched.what,
        prefix: "",
        words: &["name", "description"],
    };
    found(
        body,
        (finder, searched.index),
        (searched.table, &entries),
        pretty,
    )
}

/// Answers the search `body` over the `entries` of `table`, where OpenSearch has the index `index`.
pub(crate) fn found<T>(
    body: &[u8],
    (finder, index): (Finder, &str),
    (table, entries): (&Table<T>, &[Entry]),
    pretty: bool,
) -> Result<Response, OpenSearchError> {
    let body = parse(body, "request body or source parameter is required")?;
    let (total, page) = finder
        .find(&body, entries)
        .map_err(OpenSearchError::illegal_argument)?;
    let hits = page.into_iter().filter_map(|at| {
        let entry = &entries[at];
        let kept = table.entries.get(&entry.id)?;
        Some(json!({
            "_index": index,
            "_id": entry.id,
            "_version": kept.version,
            "_seq_no": kept.seq_no,
            "_primary_term": 1,
            "_score": 1.0,
            "_source": entry.source,
        }))
    });
    let hits: Vec<Value> = hits.collect();
    Ok(render::json(&edgewit_find::answer(total, &hits), pretty))
}

/// Checks that the cluster trusts every URL of `connector`.
fn trust(state: &AppState) -> impl Fn(&Connector) -> Result<(), edgewit_ml::Refusal> + use<> {
    let node = std::sync::Arc::clone(&state.node);
    move |connector| {
        let urls = connector.urls()?;
        urls.iter()
            .try_for_each(|url| node.ml.trusted.check(&node.settings, url))
    }
}
