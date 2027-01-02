//! `/_plugins/_query/_datasources` (ADR 0513): the data outside Edgewit that PPL reads, each a Prometheus server.
//! <https://docs.opensearch.org/3.10/dashboards/management/data-sources/>

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::{StatusCode, Uri, header::CONTENT_TYPE},
    response::{IntoResponse, Response},
};
use edgewit_datasource::{
    Fault,
    source::{Given, Source, own},
};
use serde_json::{Value, json};

use crate::{detectors, error::OpenSearchError, node::Node, params, render, state::AppState};

use super::counts::{CREATED, DELETED, PATCHED, READ, REPLACED};

pub(crate) mod client;
mod metrics;
pub mod store;

pub use client::{Names, Sources};

/// Whether there are data sources, how many there may be, and where none may be.
pub const ENABLED: &str = "plugins.query.datasources.enabled";
pub const LIMIT: &str = "plugins.query.datasources.limit";
pub const DENIED: &str = "plugins.query.datasources.uri.hosts.denylist";

/// The release whose nodes read metrics: an older one in the cluster would look for an index.
const SINCE: (u64, u64) = (39, 0);

type Parameters = Query<Vec<(String, String)>>;

/// `fault` as OpenSearch's plugin answers it.
pub(super) fn refused(fault: Fault) -> Response {
    if fault.is_of_body {
        return OpenSearchError::illegal_argument(fault.details).into_response();
    }
    let status = StatusCode::from_u16(fault.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let body = json!({
        "status": fault.status,
        "error": {
            "type": fault.kind,
            "reason": reason(fault.status, "Invalid Request"),
            "details": fault.details,
        },
    });
    let kind = [(CONTENT_TYPE, "application/json; charset=UTF-8")];
    (status, kind, format!("{body:#}")).into_response()
}

/// What the plugin calls an error with `status`, which is `wrong` when it is the request's own.
fn reason(status: u16, wrong: &'static str) -> &'static str {
    if status == 400 {
        wrong
    } else {
        "There was internal problem at backend"
    }
}

/// Refuses a request while there are no data sources, as `kind` of Java's.
pub(super) fn check(node: &Node, kind: &'static str) -> Result<(), Fault> {
    if node.settings.is_on(ENABLED) {
        return Ok(());
    }
    Err(Fault {
        kind,
        ..Fault::bad(format!("{ENABLED} setting is false"))
    })
}

fn enabled(node: &Node) -> Result<(), Response> {
    check(node, "OpenSearchStatusException").map_err(refused)
}

/// What the body of a request says about a source.
fn given(body: &[u8]) -> Result<Given, Response> {
    let body = detectors::parse(body)?;
    Given::read(body.as_object().unwrap_or(&serde_json::Map::new())).map_err(refused)
}

fn missing(name: &str) -> Fault {
    Fault::missing(format!("DataSource with name {name} doesn't exist."))
}

fn said(what: &str, name: &str) -> Value {
    format!("{what} DataSource with name {name}").into()
}

/// Handles `GET /_plugins/_query/_datasources`.
///
/// # Errors
///
/// 400 for an unrecognized parameter, and while data sources are turned off.
#[utoipa::path(
    get,
    path = "/_plugins/_query/_datasources",
    responses((status = 200, description = "The data sources, without their credentials."))
)]
pub async fn list(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Parameters,
) -> Result<Response, Response> {
    let list = async {
        let pretty = detectors::checked(&uri, &query, &[])?;
        enabled(&state.node)?;
        let stored = store::read(&state.node).await?;
        let shown: Vec<Value> = stored.sources.values().map(Source::shown).collect();
        Ok(render::json(&shown.into(), pretty))
    };
    READ.count(list.await)
}

/// Handles `GET /_plugins/_query/_datasources/{name}`.
///
/// # Errors
///
/// 404: there is none of this name.
#[utoipa::path(
    get,
    path = "/_plugins/_query/_datasources/{name}",
    params(("name" = String, Path, description = "The name of a data source.")),
    responses(
        (status = 200, description = "The data source, without its credentials."),
        (status = 404, description = "There is no data source of this name."),
    )
)]
pub async fn get(
    State(state): State<AppState>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Parameters,
) -> Result<Response, Response> {
    let get = async {
        let pretty = detectors::checked(&uri, &query, &[])?;
        enabled(&state.node)?;
        own(&name, "fetch").map_err(refused)?;
        let stored = store::read(&state.node).await?;
        let source = stored.sources.get(&name);
        let source = source.ok_or_else(|| refused(missing(&name)))?;
        Ok(render::json(&source.shown(), pretty))
    };
    READ.count(get.await)
}

/// Handles `POST /_plugins/_query/_datasources`.
///
/// # Errors
///
/// 400 for a source that is incomplete, unknown to the network or on the deny list, for a name that is taken, and for
/// more sources than the limit.
#[utoipa::path(
    post,
    path = "/_plugins/_query/_datasources",
    responses(
        (status = 201, description = "The data source was created."),
        (status = 400, description = "The data source is not complete, or its name is taken."),
    )
)]
pub async fn create(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Parameters,
    body: Bytes,
) -> Result<Response, Response> {
    let create = async {
        let pretty = detectors::checked(&uri, &query, &[])?;
        enabled(&state.node)?;
        let source = given(&body)?.whole("create").map_err(refused)?;
        ready(&state, &source).await?;
        let name = source.name.clone();
        let limit = state.node.settings.value(LIMIT);
        store::change(&state.node, move |stored| {
            if stored.sources.contains_key(&source.name) {
                let why = format!("A datasource already exists with name: {}", source.name);
                return Err(Fault::bad(why));
            }
            let most = limit.parse().unwrap_or(usize::MAX);
            if stored.sources.len() >= most {
                return Err(Fault {
                    kind: "IllegalStateException",
                    ..Fault::bad(format!(
                        "domain concurrent datasources can not exceed {most}"
                    ))
                });
            }
            stored.sources.insert(source.name.clone(), source);
            Ok(())
        })
        .await?;
        let mut answer = render::json(&said("Created", &name), pretty);
        *answer.status_mut() = StatusCode::CREATED;
        Ok(answer)
    };
    CREATED.count(create.await)
}

/// Checks that `source` is complete, that its servers are ones that may be asked, and that every node knows what it is.
async fn ready(state: &AppState, source: &Source) -> Result<(), Response> {
    source.check().map_err(refused)?;
    let since = state.engine.check_since("a data source", SINCE);
    since.map_err(OpenSearchError::from)?;
    let sources = &state.node.sources;
    sources.reach(&state.node, source).await.map_err(refused)
}

/// Handles `PUT /_plugins/_query/_datasources`.
///
/// # Errors
///
/// 404 when there is no source of the name, else those of [`create`].
#[utoipa::path(
    put,
    path = "/_plugins/_query/_datasources",
    responses(
        (status = 200, description = "The data source was replaced."),
        (status = 400, description = "The data source is not complete."),
        (status = 404, description = "There is no data source of this name."),
    )
)]
pub async fn replace(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Parameters,
    body: Bytes,
) -> Result<Response, Response> {
    let replace = async {
        let pretty = detectors::checked(&uri, &query, &[])?;
        enabled(&state.node)?;
        let source = given(&body)?.whole("update").map_err(refused)?;
        ready(&state, &source).await?;
        let name = source.name.clone();
        store::change(&state.node, move |stored| {
            match stored.sources.get_mut(&source.name) {
                Some(kept) => *kept = source,
                None => return Err(unknown(&source.name)),
            }
            Ok(())
        })
        .await?;
        Ok(render::json(&said("Updated", &name), pretty))
    };
    REPLACED.count(replace.await)
}

fn unknown(name: &str) -> Fault {
    Fault::missing(format!("Datasource with name: {name} doesn't exist"))
}

/// Handles `PATCH /_plugins/_query/_datasources`.
///
/// # Errors
///
/// As [`replace`].
#[utoipa::path(
    patch,
    path = "/_plugins/_query/_datasources",
    responses(
        (status = 200, description = "What the body names was changed."),
        (status = 400, description = "The data source would not be complete."),
        (status = 404, description = "There is no data source of this name."),
    )
)]
pub async fn change(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Parameters,
    body: Bytes,
) -> Result<Response, Response> {
    let change = async {
        let pretty = detectors::checked(&uri, &query, &[])?;
        enabled(&state.node)?;
        let given = given(&body)?;
        let name = given.name().map_err(refused)?.to_owned();
        own(&name, "update").map_err(refused)?;
        let stored = store::read(&state.node).await?;
        let source = stored.sources.get(&name).cloned();
        let before = source.ok_or_else(|| refused(missing(&name)))?;
        let mut source = before.clone();
        given.change(&mut source).map_err(refused)?;
        ready(&state, &source).await?;
        let changed = name.clone();
        store::change(&state.node, move |stored| {
            match stored.sources.get_mut(&changed) {
                // Somebody else changed it while its servers were looked up.
                Some(kept) if *kept != before => Err(Fault {
                    status: 409,
                    ..Fault::bad(format!(
                        "DataSource with name {changed} was changed meanwhile"
                    ))
                }),
                Some(kept) => {
                    *kept = source;
                    Ok(())
                }
                None => Err(missing(&changed)),
            }
        })
        .await?;
        Ok(render::json(&said("Updated", &name), pretty))
    };
    PATCHED.count(change.await)
}

/// Handles `DELETE /_plugins/_query/_datasources/{name}`.
///
/// # Errors
///
/// As [`get`].
#[utoipa::path(
    delete,
    path = "/_plugins/_query/_datasources/{name}",
    params(("name" = String, Path, description = "The name of a data source.")),
    responses(
        (status = 204, description = "The data source is gone. Its server keeps its data."),
        (status = 404, description = "There is no data source of this name."),
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Parameters,
) -> Result<Response, Response> {
    let delete = async {
        params::check(&uri, &query, &[])?;
        enabled(&state.node)?;
        own(&name, "delete").map_err(refused)?;
        store::change(&state.node, move |stored| {
            let removed = stored.sources.remove(&name);
            removed.map(|_| ()).ok_or_else(|| unknown(&name))
        })
        .await?;
        Ok(StatusCode::NO_CONTENT.into_response())
    };
    DELETED.count(delete.await)
}
