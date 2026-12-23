//! The API of the monitors: `_plugins/_alerting/monitors`.

use std::sync::{Arc, PoisonError};

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::{StatusCode, Uri},
    response::Response,
};
use edgewit_alerting::{
    Refusal, find,
    monitor::{Input, Monitor},
};
use edgewit_core::{
    engine::Engine,
    error::{ErrorKind, IndexError},
    id,
};
use edgewit_security::user::User;
use serde_json::{Value, json};

use super::{
    Params, parse,
    run::Run,
    store::{self, Monitors, Stored},
};
use crate::{
    error::OpenSearchError,
    indices::blocking,
    params, render,
    security::{Caller, audit::now_millis, on_behalf},
    state::AppState,
};

/// The permission a monitor's user needs on the indices it searches.
const SEARCH: &str = "indices:data/read/search";

/// The most monitors there can be, as in OpenSearch.
const MAX_MONITORS: usize = 1000;

/// The index that OpenSearch keeps monitors in, which its answers name.
const INDEX: &str = ".opendistro-alerting-config";

const WRITE_PARAMS: &[&str] = &["refresh", "if_seq_no", "if_primary_term"];

/// Handles `POST /_plugins/_alerting/monitors`: makes a monitor.
///
/// # Errors
///
/// 400 for a monitor that cannot be used, 404 for an index that is not there, 403 when the user may not search it.
#[utoipa::path(
    post,
    path = "/_plugins/_alerting/monitors",
    responses(
        (status = 201, description = "The monitor, with its `_id`."),
        (status = 400, description = "A monitor that cannot be used."),
        (status = 404, description = "An index is not there.")
    )
)]
pub async fn create(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, WRITE_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let (monitor, user) = requested(&state, caller, &body)?;
    let answer = change(&state, move |monitors| {
        if monitors.monitors.len() >= MAX_MONITORS {
            return Err(Refusal::bad(format!(
                "This request would create more than the allowed monitors [{MAX_MONITORS}]."
            )));
        }
        let id = id::generate().map_err(|err| Refusal::status(500, err.to_string()))?;
        Ok(put(monitors, &id, 1, &monitor, user))
    })
    .await?;
    let mut response = render::json(&answer, pretty);
    *response.status_mut() = StatusCode::CREATED;
    Ok(response)
}

/// Handles `PUT /_plugins/_alerting/monitors/{id}`: replaces a monitor, which then searches as this user.
///
/// # Errors
///
/// Those of `POST`; 404 without the id, 409 when it changed since `if_seq_no`.
#[utoipa::path(
    put,
    path = "/_plugins/_alerting/monitors/{id}",
    params(("id" = String, Path, description = "The monitor.")),
    responses(
        (status = 200, description = "The monitor."),
        (status = 404, description = "No such monitor."),
        (status = 409, description = "It changed since `if_seq_no`.")
    )
)]
pub async fn update(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, WRITE_PARAMS)?;
    let pretty = render::is_pretty(&query)?;
    let (monitor, user) = requested(&state, caller, &body)?;
    let expected = (
        number(&query, "if_seq_no")?,
        number(&query, "if_primary_term")?,
    );
    let answer = change(&state, move |monitors| {
        let old = monitors.monitors.get(&id).ok_or_else(|| missing(&id))?;
        let is_same = expected.0.is_none_or(|seq_no| seq_no == old.seq_no)
            && expected.1.is_none_or(|term| term == 1);
        if !is_same {
            return Err(Refusal::status(
                409,
                format!("Document version conflict putting {id} in index {INDEX}"),
            ));
        }
        let version = old.version + 1;
        let monitor = match Monitor::read(&old.monitor) {
            Ok(old) => monitor.replacing(&old),
            Err(_) => monitor,
        };
        Ok(put(monitors, &id, version, &monitor, user))
    })
    .await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `DELETE /_plugins/_alerting/monitors/{id}`. Its alerts go into the history.
///
/// # Errors
///
/// 404 without the id.
#[utoipa::path(
    delete,
    path = "/_plugins/_alerting/monitors/{id}",
    params(("id" = String, Path, description = "The monitor.")),
    responses(
        (status = 200, description = "`_id` and `_version`."),
        (status = 404, description = "No such monitor.")
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["refresh"])?;
    let pretty = render::is_pretty(&query)?;
    let gone = id.clone();
    let removed = change(&state, move |monitors| {
        let removed = monitors.monitors.remove(&gone);
        monitors.next += u64::from(removed.is_some());
        Ok(removed)
    })
    .await?;
    let removed = removed
        .ok_or_else(|| IndexError::of(ErrorKind::StatusException, missing(&id).reason))
        .map_err(OpenSearchError::from)?;
    let answer = json!({"_id": id, "_version": removed.version + 1});
    Ok(render::json(&answer, pretty))
}

/// Handles `GET /_plugins/_alerting/monitors/{id}`.
///
/// # Errors
///
/// 404 without the id.
#[utoipa::path(
    get,
    path = "/_plugins/_alerting/monitors/{id}",
    params(("id" = String, Path, description = "The monitor.")),
    responses(
        (status = 200, description = "The monitor."),
        (status = 404, description = "No such monitor.")
    )
)]
pub async fn get(
    State(state): State<AppState>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["version"])?;
    let pretty = render::is_pretty(&query)?;
    let monitors = load(&state).await?;
    let stored = monitors.monitors.get(&id);
    let stored = stored.ok_or_else(|| refused(Refusal::status(404, "Monitor not found.")))?;
    let mut answer = shown(&id, stored);
    answer["associated_workflows"] = json!([]);
    Ok(render::json(&answer, pretty))
}

/// Handles `POST /_plugins/_alerting/monitors/_search`: finds monitors with a query over their fields.
///
/// # Errors
///
/// 400 for a query that is not supported here.
#[utoipa::path(
    post,
    path = "/_plugins/_alerting/monitors/_search",
    responses(
        (status = 200, description = "The monitors as search hits."),
        (status = 400, description = "A query that is not supported here.")
    )
)]
pub async fn search_post(
    state: State<AppState>,
    uri: Uri,
    query: Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    search(state, uri, query, body).await
}

/// Handles `GET /_plugins/_alerting/monitors/_search`, which does what `POST` does.
///
/// # Errors
///
/// Those of `POST`.
#[utoipa::path(
    get,
    path = "/_plugins/_alerting/monitors/_search",
    responses((status = 200, description = "The monitors as search hits."))
)]
pub async fn search(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    if body.is_empty() {
        let reason = "request body or source parameter is required";
        return Err(OpenSearchError::from(IndexError::parse(reason)).into());
    }
    let body = parse(&body)?;
    let monitors = load(&state).await?;
    let entries: Vec<find::Entry> = monitors
        .monitors
        .iter()
        .map(|(id, stored)| find::Entry {
            id: id.clone(),
            source: stored.monitor.clone(),
        })
        .collect();
    let (total, page) = find::monitors(&body, &entries).map_err(refused)?;
    let hits = page.into_iter().filter_map(|at| {
        let id = &entries[at].id;
        let mut hit = shown(id, monitors.monitors.get(id)?);
        let source = hit["monitor"].take();
        hit.as_object_mut()?.remove("monitor");
        hit["_index"] = json!(INDEX);
        hit["_score"] = json!(1.0);
        hit["_source"] = source;
        Some(hit)
    });
    let hits: Vec<Value> = hits.collect();
    Ok(render::json(&find::answer(total, &hits), pretty))
}

/// Handles `POST /_plugins/_alerting/monitors/{id}/_execute`: runs a monitor now, with the permissions of this user.
///
/// # Errors
///
/// 404 without the id, 403 when the user may not search its indices.
#[utoipa::path(
    post,
    path = "/_plugins/_alerting/monitors/{id}/_execute",
    params(
        ("id" = String, Path, description = "The monitor."),
        ("dryrun" = Option<bool>, Query, description = "Whether to send and keep nothing.")
    ),
    responses(
        (status = 200, description = "What the triggers found and what was sent."),
        (status = 404, description = "No such monitor.")
    )
)]
pub async fn execute(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    let monitors = load(&state).await?;
    let stored = monitors.monitors.get(&id).ok_or_else(|| {
        refused(Refusal::status(
            404,
            format!("Can't find monitor with id: {id}"),
        ))
    })?;
    let monitor = Monitor::read(&stored.monitor).map_err(refused)?;
    let user = authorized(&state, caller, &monitor)?;
    let busy = state.node.alerting.busy(&id);
    let _busy = busy.lock().await;
    let stored = Some((id.as_str(), stored.version));
    run(&state, (&uri, &query), stored, &monitor, user.as_ref()).await
}

/// Handles `POST /_plugins/_alerting/monitors/_execute`: runs the monitor in the body without storing it.
///
/// # Errors
///
/// Those of making it.
#[utoipa::path(
    post,
    path = "/_plugins/_alerting/monitors/_execute",
    params(("dryrun" = Option<bool>, Query, description = "Whether to send nothing.")),
    responses(
        (status = 200, description = "What the triggers found and what was sent."),
        (status = 400, description = "A monitor that cannot be used.")
    )
)]
pub async fn try_out(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    uri: Uri,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    let (monitor, user) = requested(&state, caller, &body)?;
    run(&state, (&uri, &query), None, &monitor, user.as_ref()).await
}

async fn run(
    state: &AppState,
    (uri, query): (&Uri, &Params),
    id: Option<(&str, u64)>,
    monitor: &Monitor,
    user: Option<&User>,
) -> Result<Response, Response> {
    params::check(uri, query, &["dryrun", "period_end"])?;
    let pretty = render::is_pretty(query)?;
    let end = number(query, "period_end")?.and_then(|end| i64::try_from(end).ok());
    let api = state.node.alerting.api()?;
    let run = Run {
        node: &state.node,
        engine: &state.engine,
        api: &api,
        id,
        monitor,
        user,
        is_dry: params::boolean(query, "dryrun")?.unwrap_or(false),
    };
    let answer = run.at(end.unwrap_or_else(now_millis)).await;
    let answer = answer.map_err(|failed| refused(Refusal::status(failed.status, failed.reason)))?;
    Ok(render::json(&answer, pretty))
}

/// The monitor in `body`, and the user it searches as.
fn requested(
    state: &AppState,
    caller: Option<Extension<Caller>>,
    body: &[u8],
) -> Result<(Monitor, Option<User>), Response> {
    let body = parse(body)?;
    let mut without_id = None;
    let monitor = Monitor::parse(&body, now_millis(), &mut || {
        id::generate().unwrap_or_else(|err| {
            without_id = Some(err.to_string());
            String::new()
        })
    });
    if let Some(reason) = without_id {
        return Err(refused(Refusal::status(500, reason)).into());
    }
    let monitor = monitor.map_err(refused)?;
    if let Some(Input::Search { indices, .. }) = &monitor.input {
        check_indices(&state.engine, indices)?;
    }
    let user = authorized(state, caller, &monitor)?;
    Ok((monitor, user))
}

/// Refuses names of indices that are not there. A pattern may match nothing yet, and another cluster is asked later.
fn check_indices(engine: &Engine, indices: &[String]) -> Result<(), OpenSearchError> {
    let is_here = |index: &&String| !index.contains(':') && !index.starts_with('<');
    for index in indices.iter().filter(is_here) {
        engine.catalog().resolve(index).map_err(|err| {
            refused(Refusal {
                status: 404,
                cause: "org.opensearch.index.IndexNotFoundException",
                reason: err.reason,
            })
        })?;
    }
    Ok(())
}

/// The caller, who has to be allowed to search what `monitor` does. None when security is off.
fn authorized(
    state: &AppState,
    caller: Option<Extension<Caller>>,
    monitor: &Monitor,
) -> Result<Option<User>, OpenSearchError> {
    let forwarder = &state.node.forwarder;
    if !forwarder.secured {
        return Ok(None);
    }
    let user = caller.map(|caller| caller.0.0.user.clone());
    let (Some(layer), Some(user)) = (forwarder.security.get(), user) else {
        return Err(OpenSearchError::security(
            "a monitor needs the user who writes it, sign in",
        ));
    };
    if let Some(Input::Search { indices, .. }) = &monitor.input {
        for index in indices.iter().filter(|index| !index.contains(':')) {
            on_behalf::allowed(layer, user.clone(), SEARCH, index)?;
        }
    }
    Ok(Some(user))
}

/// Stores `monitor` as the `version` of `id`, and answers what the API shows.
fn put(
    monitors: &mut Monitors,
    id: &str,
    version: u64,
    monitor: &Monitor,
    user: Option<User>,
) -> Value {
    let stored = Stored {
        version,
        seq_no: monitors.next,
        monitor: monitor.render(),
        user,
    };
    monitors.next += 1;
    let answer = shown(id, &stored);
    monitors.monitors.insert(id.to_owned(), stored);
    answer
}

fn shown(id: &str, stored: &Stored) -> Value {
    json!({
        "_id": id,
        "_version": stored.version,
        "_seq_no": stored.seq_no,
        "_primary_term": 1,
        "monitor": stored.monitor,
    })
}

fn missing(id: &str) -> Refusal {
    Refusal::status(404, format!("Monitor with {id} is not found"))
}

fn refused(refusal: Refusal) -> OpenSearchError {
    refusal.into()
}

/// The parameter `name` as a whole number.
fn number(query: &Params, name: &str) -> Result<Option<u64>, OpenSearchError> {
    let parsed = params::last(query, name).map(|text| {
        text.parse().map_err(|_| {
            OpenSearchError::illegal_argument(format!(
                "Failed to parse long parameter [{name}] with value [{text}]"
            ))
        })
    });
    parsed.transpose()
}

/// Applies `edit` to the monitors, stores them, and answers what `edit` does.
async fn change<T: Send + 'static>(
    state: &AppState,
    edit: impl FnOnce(&mut Monitors) -> Result<T, Refusal> + Send + 'static,
) -> Result<T, OpenSearchError> {
    let node = Arc::clone(&state.node);
    let answer = blocking(move || {
        let file = node.alerting.file.lock();
        let _file = file.unwrap_or_else(PoisonError::into_inner);
        let mut monitors = store::load(&node.data_dir)?;
        let answer = edit(&mut monitors);
        if answer.is_ok() {
            store::save(&node.data_dir, &monitors)?;
        }
        Ok(answer)
    })
    .await?;
    answer.map_err(refused)
}

async fn load(state: &AppState) -> Result<Monitors, OpenSearchError> {
    let node = Arc::clone(&state.node);
    blocking(move || Ok(store::load(&node.data_dir)?)).await
}
