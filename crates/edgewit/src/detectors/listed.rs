//! Searches over the detectors and over what they do, and whether there is one with a name.

use axum::{
    body::Bytes,
    extract::{Query, State},
    http::Uri,
    response::Response,
};
use edgewit_detector::definition::Purpose;
use edgewit_find::{Entry, Finder};
use serde_json::{Value, json};

use super::{Params, checked, parse, store};
use crate::{error::OpenSearchError, params, render, state::AppState};

/// Handles `GET /_plugins/_anomaly_detection/detectors/_search`: searches the detectors.
///
/// # Errors
///
/// 400 for a search that Edgewit cannot run.
#[utoipa::path(
    get,
    path = "/_plugins/_anomaly_detection/detectors/_search",
    responses(
        (status = 200, description = "The detectors that match."),
        (status = 400, description = "A search that Edgewit cannot run.")
    )
)]
pub async fn search(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let answer = all(&state, Purpose::Detect, &body).await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `POST /_plugins/_anomaly_detection/detectors/_search`: the search of `GET`.
///
/// # Errors
///
/// 400 for a search that Edgewit cannot run.
#[utoipa::path(
    post,
    path = "/_plugins/_anomaly_detection/detectors/_search",
    responses(
        (status = 200, description = "The detectors that match."),
        (status = 400, description = "A search that Edgewit cannot run.")
    )
)]
pub async fn search_post(
    state: State<AppState>,
    uri: Uri,
    query: Params,
    body: Bytes,
) -> Result<Response, Response> {
    search(state, uri, query, body).await
}

/// Handles `GET /_plugins/_anomaly_detection/detectors/tasks/_search`: searches what the detectors do now and did last,
/// with the documents that come in and with old ones.
///
/// # Errors
///
/// 400 for a search that Edgewit cannot run.
#[utoipa::path(
    get,
    path = "/_plugins/_anomaly_detection/detectors/tasks/_search",
    responses(
        (status = 200, description = "The tasks that match."),
        (status = 400, description = "A search that Edgewit cannot run.")
    )
)]
pub async fn tasks(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    let answer = all_tasks(&state, Purpose::Detect, &body).await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `POST /_plugins/_anomaly_detection/detectors/tasks/_search`: the search of `GET`.
///
/// # Errors
///
/// 400 for a search that Edgewit cannot run.
#[utoipa::path(
    post,
    path = "/_plugins/_anomaly_detection/detectors/tasks/_search",
    responses(
        (status = 200, description = "The tasks that match."),
        (status = 400, description = "A search that Edgewit cannot run.")
    )
)]
pub async fn tasks_post(
    state: State<AppState>,
    uri: Uri,
    query: Params,
    body: Bytes,
) -> Result<Response, Response> {
    tasks(state, uri, query, body).await
}

/// What the search `body` finds in the definitions of this `purpose`.
pub(crate) async fn all(
    state: &AppState,
    purpose: Purpose,
    body: &Bytes,
) -> Result<Value, OpenSearchError> {
    let stored = store::read(&state.node, purpose).await?;
    let entries = stored.detectors.iter().map(|(id, entry)| Entry {
        id: id.clone(),
        source: entry.detector.clone(),
    });
    let numbers = |id: &str| {
        let entry = stored.detectors.get(id);
        entry.map_or((1, 0), |entry| (entry.version, entry.seq_no))
    };
    let what = match purpose {
        Purpose::Detect => "detectors",
        Purpose::Forecast => "forecasters",
    };
    let entries: Vec<Entry> = entries.collect();
    found(body, (what, purpose.indices().0), &entries, numbers)
}

/// What the search `body` finds in the tasks of those of this `purpose`.
pub(crate) async fn all_tasks(
    state: &AppState,
    purpose: Purpose,
    body: &Bytes,
) -> Result<Value, OpenSearchError> {
    let stored = store::read(&state.node, purpose).await?;
    let entries = stored.detectors.iter().flat_map(|(id, entry)| {
        let tasks = entry.live.iter().chain(&entry.past);
        tasks.map(move |task| {
            let mut source = task.render(id);
            // The id of the document says it.
            if let Some(fields) = source.as_object_mut() {
                fields.remove("task_id");
            }
            Entry {
                id: task.id.clone(),
                source,
            }
        })
    });
    let entries: Vec<Entry> = entries.collect();
    found(body, ("tasks", purpose.indices().1), &entries, |_| (1, 0))
}

/// How many there are of this `purpose`, as the API says it.
pub(crate) async fn counted(state: &AppState, purpose: Purpose) -> Result<Value, OpenSearchError> {
    let count = store::read(&state.node, purpose).await?.detectors.len();
    Ok(json!({"count": count, "match": false}))
}

/// Whether there is one of this `purpose` with this `name`, as the API says it.
pub(crate) async fn matched(
    state: &AppState,
    purpose: Purpose,
    name: &str,
) -> Result<Value, OpenSearchError> {
    let stored = store::read(&state.node, purpose).await?;
    let mut all = stored.detectors.values();
    let is = all.any(|entry| entry.detector["name"] == name);
    Ok(json!({"count": 0, "match": is}))
}

/// What the search `body` finds in `entries`, which are called `what` and shown as documents of `index`. `numbers` are
/// the version and the `_seq_no` of one.
fn found(
    body: &Bytes,
    (what, index): (&'static str, &str),
    entries: &[Entry],
    numbers: impl Fn(&str) -> (u64, u64),
) -> Result<Value, OpenSearchError> {
    let body = parse(body)?;
    let finder = Finder {
        what,
        prefix: "",
        words: &["name", "description"],
    };
    let found = finder.find(&body, entries);
    let (total, page) = found.map_err(OpenSearchError::illegal_argument)?;
    let hits = page.into_iter().map(|at| {
        let entry = &entries[at];
        let (version, seq_no) = numbers(&entry.id);
        json!({
            "_index": index,
            "_id": entry.id,
            "_version": version,
            "_seq_no": seq_no,
            "_primary_term": 1,
            "_score": 1.0,
            "_source": entry.source,
        })
    });
    Ok(edgewit_find::answer(total, &hits.collect::<Vec<_>>()))
}

/// Handles `GET /_plugins/_anomaly_detection/detectors/count`: how many detectors there are.
///
/// # Errors
///
/// The detectors cannot be read.
#[utoipa::path(
    get,
    path = "/_plugins/_anomaly_detection/detectors/count",
    responses((status = 200, description = "The `count`."))
)]
pub async fn count(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &[])?;
    Ok(render::json(
        &counted(&state, Purpose::Detect).await?,
        pretty,
    ))
}

/// Handles `GET /_plugins/_anomaly_detection/detectors/match`: whether there is a detector with this `name`.
///
/// # Errors
///
/// 400 without a `name`.
#[utoipa::path(
    get,
    path = "/_plugins/_anomaly_detection/detectors/match",
    params(("name" = String, Query, description = "The name of a detector.")),
    responses((status = 200, description = "Whether there is a `match`."))
)]
pub async fn matches(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    let pretty = checked(&uri, &query, &["name"])?;
    let Some(name) = params::last(&query, "name") else {
        return Err(OpenSearchError::illegal_argument("The parameter [name] is required").into());
    };
    let answer = matched(&state, Purpose::Detect, name).await?;
    Ok(render::json(&answer, pretty))
}
