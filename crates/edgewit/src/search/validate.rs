//! `GET|POST /_validate/query` and `/{index}/_validate/query` (ADR 0045): whether a query is valid on each index,
//! with `explain` the query as Lucene shows it, or the error.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/validate/>

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::{
    error::{ErrorKind, IndexError},
    search::{self, validate::unparsed},
};
use serde_json::{Map, Value, json};

use super::url_query;
use crate::{
    cluster::validate::{Shown, show},
    error::OpenSearchError,
    index_options,
    indices::{blocking, reject_path},
    params,
    preference::Only,
    render,
    security::{
        Caller,
        restrictions::{self, Reader},
    },
    state::AppState,
};

const PARAMS: &[&str] = &[
    "explain",
    "rewrite",
    "all_shards",
    "q",
    "df",
    "default_operator",
    "analyzer",
    "analyze_wildcard",
    "lenient",
    "ignore_unavailable",
    "allow_no_indices",
    "expand_wildcards",
];

type Params = Query<Vec<(String, String)>>;

/// Handles `GET /_validate/query`: on every index.
///
/// # Errors
///
/// 400 for an unrecognized parameter, and in a cluster.
#[utoipa::path(
    get,
    path = "/_validate/query",
    responses((status = 200, description = "`valid`, and with `explain` each index's explanation."))
)]
pub async fn get_all(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let reader = Reader::new(caller.as_deref());
    answer(state, reader, "_all".to_owned(), &uri, &query, body).await
}

/// Handles `POST /_validate/query`, as `GET`.
///
/// # Errors
///
/// As [`get_all`].
#[utoipa::path(
    post,
    path = "/_validate/query",
    responses((status = 200, description = "`valid`, and with `explain` each index's explanation."))
)]
pub async fn post_all(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let reader = Reader::new(caller.as_deref());
    answer(state, reader, "_all".to_owned(), &uri, &query, body).await
}

/// Handles `GET /{index}/_validate/query`.
///
/// # Errors
///
/// As [`get_all`], and 404 for a missing index.
#[utoipa::path(
    get,
    path = "/{index}/_validate/query",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "`valid`, and with `explain` each index's explanation."))
)]
pub async fn get(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    reject_path(&Method::GET, uri.path(), &index)?;
    let reader = Reader::new(caller.as_deref());
    answer(state, reader, index, &uri, &query, body).await
}

/// Handles `POST /{index}/_validate/query`, as `GET`.
///
/// # Errors
///
/// As [`get`].
#[utoipa::path(
    post,
    path = "/{index}/_validate/query",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "`valid`, and with `explain` each index's explanation."))
)]
pub async fn post(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    reject_path(&Method::POST, uri.path(), &index)?;
    let reader = Reader::new(caller.as_deref());
    answer(state, reader, index, &uri, &query, body).await
}

async fn answer(
    state: AppState,
    reader: Reader,
    index: String,
    uri: &Uri,
    query: &[(String, String)],
    body: Bytes,
) -> Result<Response, Response> {
    // With a body, OpenSearch reads no `q` parameters, so it refuses them as unrecognized.
    let has_body = !body.iter().all(u8::is_ascii_whitespace);
    let allowed: Vec<&str> = PARAMS
        .iter()
        .copied()
        .filter(|param| !has_body || !url_query::is_query_param(param))
        .collect();
    params::check(uri, query, &allowed)?;
    let pretty = render::is_pretty(query)?;
    let explain = params::boolean(query, "explain")?.unwrap_or(false);
    let all_shards = params::boolean(query, "all_shards")?.unwrap_or(false);
    let rewrite = params::boolean(query, "rewrite")?.unwrap_or(false);
    let catalog = state.engine.catalog();
    let index = index_options::needed(catalog, query, &index)?;
    // A closed index is not checked, also when it is named.
    let index = catalog
        .without_closed(&index)
        .unwrap_or_else(index_options::nothing);
    if state.cluster.is_some() && reader.restricts() {
        return Err(OpenSearchError::illegal_argument(
            "[_validate/query] is not supported by Edgewit in a cluster yet for a user whose roles restrict documents or fields",
        )
        .into());
    }
    let body = url_query::apply(query, body)?;
    let parsed = search::request::body(&body).and_then(|node| {
        let query = search::request::count(node.as_ref())?;
        Ok((node, query))
    });
    let query = match parsed {
        // A body without a query is refused, where no body at all validates `match_all`.
        Ok((Some(node), _))
            if !node
                .fields()
                .is_some_and(|fields| fields.iter().any(|field| field.name == "query")) =>
        {
            return Err(
                OpenSearchError::from(IndexError::validation("query cannot be null")).into(),
            );
        }
        Ok((_, query)) => query,
        // A document that the query names is in an index that is not there.
        Err(error)
            if matches!(
                error.kind,
                ErrorKind::IndexNotFoundException | ErrorKind::IndexClosedException
            ) =>
        {
            return Err(OpenSearchError::from(error).into());
        }
        Err(error) if explain => {
            let answer = json!({"valid": false, "error": unparsed(error)});
            return Ok(render::json(&answer, pretty));
        }
        Err(_) => return Ok(render::json(&json!({"valid": false}), pretty)),
    };
    let checked = if let Some(cluster) = &state.cluster {
        crate::cluster::validate::validate(cluster, &state.engine, &index, &body, all_shards)
            .await?
    } else {
        let engine = state.engine;
        blocking(move || {
            let (targets, filters) = restrictions::targets_to_show(&engine, &reader, &index)?;
            let targets = Only::default().keep(&engine, &index, targets);
            Ok(show(search::validate::validate(
                &targets, &query, &filters, all_shards,
            )))
        })
        .await?
    };
    // As in OpenSearch, any of the three shows the query.
    let answer = respond(&checked, explain || rewrite || all_shards, all_shards);
    Ok(render::json(&answer, pretty))
}

fn respond(checked: &[Shown], explain: bool, all_shards: bool) -> Value {
    let valid = checked.iter().all(|shard| shard.result.is_ok());
    let count = checked.len();
    let mut answer = json!({
        "_shards": {"total": count, "successful": count, "failed": 0},
        "valid": valid,
    });
    if explain {
        let explanations: Vec<Value> = checked
            .iter()
            .map(|shard| {
                let mut entry = Map::new();
                entry.insert("index".to_owned(), shard.index.clone().into());
                if all_shards {
                    entry.insert("shard".to_owned(), shard.shard.into());
                }
                entry.insert("valid".to_owned(), shard.result.is_ok().into());
                match &shard.result {
                    Ok(explanation) => {
                        entry.insert("explanation".to_owned(), explanation.clone().into());
                    }
                    Err(error) => {
                        let error = format!("[{}/{}] {error}", shard.index, shard.uuid);
                        entry.insert("error".to_owned(), error.into());
                    }
                }
                Value::Object(entry)
            })
            .collect();
        answer["explanations"] = explanations.into();
    }
    answer
}

#[cfg(test)]
mod tests;
