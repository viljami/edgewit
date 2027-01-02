//! `/_plugins/_directquery` (ADR 0513): queries in the language of Prometheus, and what a server, its rules and its
//! Alertmanager know, asked through Edgewit with the credentials of a data source.
//! <https://docs.opensearch.org/3.10/sql-and-ppl/direct-query/>

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_datasource::{
    Fault, answer, direct,
    resource::Asked,
    source::{OWN, Part, Source},
    with_query,
};
use serde_json::{Map, Value, json};

use super::datasources::{
    check,
    client::{Call, find, new_id},
    refused,
};
use crate::{
    detectors,
    error::OpenSearchError,
    node::Node,
    params, render,
    security::{Caller, restrictions::Reader},
    state::AppState,
};

type Parameters = Query<Vec<(String, String)>>;
type Who = Option<Extension<Caller>>;

/// The parameters of a request that are about its answer, and not for the server.
const OURS: [&str; 4] = ["pretty", "human", "error_trace", "filter_path"];

/// The data source `name`, which `reader` may ask.
fn source(node: &Node, reader: &Reader, name: &str) -> Result<Source, Fault> {
    check(node, "IllegalAccessException")?;
    let wrong = |details: String| Fault {
        kind: "DataSourceClientException",
        ..Fault::bad(details)
    };
    if name == OWN {
        return Err(wrong("Unsupported data source type: OPENSEARCH".to_owned()));
    }
    let found = find(node, reader, name)?;
    found.ok_or_else(|| wrong(format!("Data source does not exist: {name}")))
}

/// The query that `body` asks.
fn asked(body: &[u8]) -> Result<direct::Query, Fault> {
    if body.is_empty() {
        return Err(Fault {
            kind: "OpenSearchParseException",
            ..Fault::bad("request body is required")
        });
    }
    let read = detectors::parse(body).map_err(|error| {
        Fault::bad(format!(
            "Error while parsing the direct query request: {}",
            error.reason()
        ))
    })?;
    direct::Query::read(read.as_object().unwrap_or(&Map::new()))
}

/// Handles `POST /_plugins/_directquery/_query/{source}`.
///
/// # Errors
///
/// 400 for a query that says too little, and for a data source that is not there or turned off.
#[utoipa::path(
    post,
    path = "/_plugins/_directquery/_query/{source}",
    params(("source" = String, Path, description = "The name of a data source.")),
    responses(
        (status = 200, description = "`results`, by the name of the source: the `data` of Prometheus, or an `error`."),
        (status = 400, description = "The query is not complete, or there is no such data source."),
    )
)]
pub async fn query(
    State(state): State<AppState>,
    caller: Who,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Parameters,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let node = &state.node;
    let answer = async {
        check(node, "IllegalAccessException")?;
        let asked = asked(&body)?;
        let name = asked.source.clone().unwrap_or(name);
        let source = source(node, &Reader::new(caller.as_deref()), &name)?;
        let path = with_query(&format!("/api/v1/{}", asked.api), &asked.pairs);
        let sent = Box::pin(node.sources.ask(node, &source, Call::get(&path))).await;
        // OpenSearch answers a query that failed with nothing at all.
        let data = sent
            .and_then(|(status, body)| answer::data(status, &body))
            .unwrap_or_else(|fault| json!({"error": fault.details}));
        let session = asked.session.map_or_else(new_id, Ok)?;
        Ok(json!({"queryId": new_id()?, "results": {name: data}, "sessionId": session}))
    };
    // The plugin always writes this answer over several lines.
    answer
        .await
        .map(|answer| render::json(&answer, true))
        .map_err(refused)
}

/// Handles `GET /_plugins/_directquery/_resources/{source}/{path}`.
///
/// # Errors
///
/// 400 for something that no server has, for a data source that is not there, and when the server refuses the request.
#[utoipa::path(
    get,
    path = "/_plugins/_directquery/_resources/{source}/{*path}",
    params(
        ("source" = String, Path, description = "The name of a data source."),
        ("path" = String, Path, description = "`api/v1/labels`, `api/v1/label/{name}/values`, `api/v1/metadata`, \
            `api/v1/series`, `api/v1/alerts`, `api/v1/rules`, `api/v1/rules/{namespace}`, and \
            `alertmanager/api/v2/` with `alerts`, `alerts/groups`, `receivers`, `silences` or `status`."),
    ),
    responses(
        (status = 200, description = "`data`: what the server answers."),
        (status = 400, description = "There is no such thing, or the server refuses the request."),
    )
)]
pub async fn read(
    State(state): State<AppState>,
    caller: Who,
    Path((name, path)): Path<(String, String)>,
    Query(query): Parameters,
) -> Result<Response, Response> {
    let asked = Asked::read(&parts(&path)).map_err(refused)?;
    answered(&state, caller, (&name, asked, Method::GET), &query, None).await
}

/// Handles `POST /_plugins/_directquery/_resources/{source}/{path}`.
///
/// # Errors
///
/// As [`read`], and 400 without a body.
#[utoipa::path(
    post,
    path = "/_plugins/_directquery/_resources/{source}/{*path}",
    params(
        ("source" = String, Path, description = "The name of a data source."),
        ("path" = String, Path, description = "`alertmanager/api/v2/silences` or `api/v1/rules/{namespace}`."),
    ),
    responses(
        (status = 200, description = "`data`: what the server answers, as a text."),
        (status = 400, description = "Nothing like this can be made, or the server refuses the request."),
    )
)]
pub async fn create(
    State(state): State<AppState>,
    caller: Who,
    Path((name, path)): Path<(String, String)>,
    Query(query): Parameters,
    body: Bytes,
) -> Result<Response, Response> {
    if body.is_empty() {
        let why = "The write direct resource request must have a request in the body";
        return Err(OpenSearchError::illegal_argument(why).into());
    }
    let asked = Asked::create(&parts(&path)).map_err(refused)?;
    let kind = if asked.part == Part::Ruler {
        "application/yaml"
    } else {
        "application/json"
    };
    let asked = (name.as_str(), asked, Method::POST);
    answered(&state, caller, asked, &query, Some((kind, body))).await
}

/// Handles `DELETE /_plugins/_directquery/_resources/{source}/{path}`.
///
/// # Errors
///
/// As [`read`].
#[utoipa::path(
    delete,
    path = "/_plugins/_directquery/_resources/{source}/{*path}",
    params(
        ("source" = String, Path, description = "The name of a data source."),
        ("path" = String, Path, description = "`alertmanager/api/v2/silence/{id}`, `api/v1/rules/{namespace}` or \
            `api/v1/rules/{namespace}/{group}`."),
    ),
    responses(
        (status = 200, description = "`data`: what the server answers, as a text."),
        (status = 400, description = "Nothing like this can be removed, or the server refuses the request."),
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    caller: Who,
    Path((name, path)): Path<(String, String)>,
    Query(query): Parameters,
) -> Result<Response, Response> {
    let asked = Asked::delete(&parts(&path)).map_err(refused)?;
    answered(&state, caller, (&name, asked, Method::DELETE), &query, None).await
}

fn parts(path: &str) -> Vec<&str> {
    path.split('/').collect()
}

/// What the source `name` answers, with the parameters of the request.
async fn answered(
    state: &AppState,
    caller: Who,
    (name, asked, method): (&str, Asked, Method),
    query: &[(String, String)],
    body: Option<(&'static str, Bytes)>,
) -> Result<Response, Response> {
    let pretty = render::is_pretty(query)?;
    let node = &state.node;
    let answer = async {
        let source = source(node, &Reader::new(caller.as_deref()), name)?;
        let pairs = query.iter();
        let pairs: Vec<&(String, String)> = pairs
            .filter(|(name, _)| !OURS.contains(&name.as_str()))
            .collect();
        let pairs: Vec<(&str, &str)> = pairs
            .into_iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        let path = with_query(&asked.path, &pairs);
        let call = Call {
            method,
            part: asked.part,
            path: &path,
            body,
        };
        let (status, body) = Box::pin(node.sources.ask(node, &source, call)).await?;
        asked.answer(status, &body)
    };
    let answer: Result<Value, Fault> = answer.await;
    answer
        .map(|answer| render::json(&answer, pretty))
        .map_err(refused)
}
