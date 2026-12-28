//! `GET|POST /{index}/_count` (spec §5, ADR 0008): the documents a query matches. With `min_score` or `terminate_after`
//! it is the total of a search that shows no hits, as in OpenSearch.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/count/>

use std::sync::Arc;

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::Response,
};
use edgewit_core::{engine::Engine, search};
use serde_json::{Value, json};

use super::{Request, Sent, in_body, rolled_up, run, searching, shards, timeout::with, url_query};
use crate::{
    cluster::{Cluster, ccs},
    error::OpenSearchError,
    index_options::{Closed, available_or_none},
    indices::reject_path,
    insights::Asked,
    params,
    preference::Preference,
    render,
    security::{
        Caller,
        restrictions::{self, Reader},
    },
    state::AppState,
    workload::admission,
};

/// The URL parameters `_count` takes besides the global ones.
const PARAMS: &[&str] = &[
    "preference",
    "routing",
    "q",
    "df",
    "default_operator",
    "analyzer",
    "analyze_wildcard",
    "lenient",
    "ignore_throttled",
    "ignore_unavailable",
    "allow_no_indices",
    "expand_wildcards",
    "min_score",
    "terminate_after",
];

/// Handles `POST /{index}/_count`.
///
/// # Errors
///
/// As `POST /{index}/_search`.
#[utoipa::path(
    post,
    path = "/{index}/_count",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "`count`: the documents the query matches."))
)]
pub async fn count_post(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    count(
        state,
        Request {
            method: Method::POST,
            index,
            indexless: false,
            uri,
            query,
            body,
            user: None,
            reader: Reader::new(caller.as_deref()),
        },
    )
    .await
}

/// Handles `GET /{index}/_count`, the same as `POST`.
///
/// # Errors
///
/// As `POST /{index}/_count`.
#[utoipa::path(
    get,
    path = "/{index}/_count",
    params(("index" = String, Path, description = "An index expression: names, `*` wildcards, commas or `_all`.")),
    responses((status = 200, description = "`count`: the documents the query matches."))
)]
pub async fn count_get(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    count(
        state,
        Request {
            method: Method::GET,
            index,
            indexless: false,
            uri,
            query,
            body,
            user: None,
            reader: Reader::new(caller.as_deref()),
        },
    )
    .await
}

/// Counts what `request` matches, on this node or over the cluster.
pub(super) async fn count(state: AppState, mut request: Request) -> Result<Response, Response> {
    reject_path(&request.method, request.uri.path(), &request.index)?;
    let has_body = !request.body.iter().all(u8::is_ascii_whitespace);
    let known = url_query::known(&request.query, PARAMS, has_body);
    params::check(&request.uri, &request.query, &known)?;
    request.body = url_query::apply(&request.query, request.body)?;
    let pretty = render::is_pretty(&request.query)?;
    let index = if request.indexless {
        ""
    } else {
        &request.index
    };
    let joined = admission::joined(&state.node, index);
    // OpenSearch counts with such a search.
    let source = with(&request.body, "size", &json!(0));
    let source = with(&source, "track_total_hits", &json!(i32::MAX));
    let asked = Asked::count(index, &source.into());
    let counted = counted(state.engine, state.cluster, request);
    let answer = joined.run_noted(asked, counted).await?;
    Ok(render::json(&answer, pretty))
}

async fn counted(
    engine: Arc<Engine>,
    cluster: Option<Arc<Cluster>>,
    mut request: Request,
) -> Result<Value, Response> {
    let preference = Preference::parse(&request.query).map_err(OpenSearchError::from)?;
    let remote = cluster
        .as_ref()
        .is_some_and(|cluster| ccs::names_remote(cluster, &request.index));
    if !remote {
        request.index = available_or_none(
            engine.catalog(),
            &request.query,
            &request.index,
            Closed::LeftOut,
        )?;
    }
    let body = search::request::body(&request.body).map_err(OpenSearchError::from)?;
    let query = search::request::count(body.as_ref()).map_err(OpenSearchError::from)?;
    if let Some(body) = as_search(&request.query, &request.body)? {
        let sent = Sent {
            index: request.index,
            raw: body,
            reader: request.reader,
            preference,
        };
        return searched(&engine, cluster.as_ref(), sent).await;
    }
    let index = request.index;
    let reader = request.reader;
    let rewritten = if remote {
        None
    } else {
        rolled_up::count(&engine, &index, &request.body).map_err(OpenSearchError::from)?
    };
    let (raw, query) = match rewritten {
        Some((raw, query)) => (Bytes::from(raw), query),
        None => (request.body, query),
    };
    if let Some(cluster) = cluster {
        return if ccs::names_remote(&cluster, &index) {
            ccs::count(&cluster, &engine, &index, &raw, reader.user()).await
        } else {
            let at = (&cluster, &engine, &reader);
            crate::cluster::search::count(at, &index, &raw, preference).await
        };
    }
    let (count, targets) = searching(move || {
        let (targets, filters) = restrictions::targets(&engine, &reader, &index)?;
        let targets = preference.only().searched(&engine, &index, targets)?;
        Ok((
            search::count_filtered(&targets, &query, &filters)?,
            targets.len(),
        ))
    })
    .await?;
    Ok(json!({"count": count, "_shards": shards(targets)}))
}

/// The body of the search whose total is the count, when the URL has `min_score` or `terminate_after`.
fn as_search(query: &[(String, String)], body: &[u8]) -> Result<Option<Bytes>, OpenSearchError> {
    let limit = in_body::terminate_after(query)?;
    let least = params::last(query, "min_score")
        .map(|value| {
            value.trim().parse::<f32>().map_err(|_| {
                OpenSearchError::illegal_argument(format!(
                    "Failed to parse float parameter [min_score] with value [{value}]"
                ))
            })
        })
        .transpose()?;
    if limit.is_none() && least.is_none() {
        return Ok(None);
    }
    let mut body = with(body, "size", &json!(0));
    body = with(&body, "track_total_hits", &json!(true));
    if let Some(least) = least {
        body = with(&body, "min_score", &json!(least));
    }
    if let Some(limit) = limit {
        body = with(&body, "terminate_after", &json!(limit));
    }
    Ok(Some(body.into()))
}

/// The count that the search `sent` finds.
async fn searched(
    engine: &Arc<Engine>,
    cluster: Option<&Arc<Cluster>>,
    sent: Sent,
) -> Result<Value, Response> {
    let body = search::request::body(&sent.raw).map_err(OpenSearchError::from)?;
    let parsed =
        search::request::search(body.as_ref(), None, None).map_err(OpenSearchError::from)?;
    let found = run(engine, cluster, parsed, sent).await?;
    let mut answer = json!({
        "count": found["hits"]["total"]["value"],
        "_shards": found["_shards"],
    });
    if let Some(early) = found.get("terminated_early") {
        answer["terminated_early"] = early.clone();
    }
    Ok(answer)
}
