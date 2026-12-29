//! The API of the monitors: `_plugins/_alerting/monitors`.

pub(crate) mod checks;

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::{StatusCode, Uri},
    response::Response,
};
use edgewit_alerting::{
    ILLEGAL_STATE, Refusal, limits,
    monitor::{Input, Kind, Monitor},
};
use edgewit_core::{
    error::{ErrorKind, IndexError},
    id,
};
use edgewit_find::{Entry, Finder};
use edgewit_security::user::User;
use serde_json::{Value, json};

use checks::{authorized, begin, check_limits, requested};

use super::{
    Params,
    kept::OF_MONITORS,
    parse,
    run::On,
    store::{self, Monitors, Stored},
    teams::{self, Team},
};
use crate::{
    error::OpenSearchError,
    params, render,
    security::{Caller, audit::now_millis},
    state::AppState,
};

/// The index that OpenSearch keeps monitors in, which its answers name.
const INDEX: &str = ".opendistro-alerting-config";

/// What errors call one.
pub(super) const MONITOR: &str = "monitor";

/// How a search looks through the monitors.
const MONITORS: Finder = Finder {
    what: "monitors",
    prefix: "monitor.",
    words: &["name", "workflow.name"],
};

pub(super) const WRITE_PARAMS: &[&str] = &["refresh", "if_seq_no", "if_primary_term"];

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
    let team = Team::of(&state, caller.as_ref());
    team.check().map_err(refused)?;
    let owners = team.owners(teams::asked(&body)?, None).map_err(refused)?;
    let (monitor, user) = requested(&state, caller, &body)?;
    check_limits(&monitor)?;
    let id = id::generate().map_err(|err| refused(Refusal::status(500, err.to_string())))?;
    // So that the job does not run it before it is known where that starts.
    let busy = state.node.alerting.busy(&id);
    let _busy = busy.lock().await;
    checks::queries(&state, &monitor, user.as_ref()).await?;
    begin(&state, &id, &monitor, &[]).await?;
    let answer = store::change(&state, move |monitors| {
        let most = limits::get().monitors;
        if monitors.monitors.len() >= most {
            return Err(Refusal::bad(format!(
                "This request would create more than the allowed monitors [{most}]."
            )));
        }
        Ok(put(monitors, (&id, 1), &monitor, (user, owners)))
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
    let team = Team::of(&state, caller.as_ref());
    team.check().map_err(refused)?;
    let asked = teams::asked(&body)?;
    let (monitor, user) = requested(&state, caller, &body)?;
    check_limits(&monitor)?;
    let expected = (
        number(&query, "if_seq_no")?,
        number(&query, "if_primary_term")?,
    );
    let busy = state.node.alerting.busy(&id);
    let _busy = busy.lock().await;
    if let Some(old) = store::read(&state).await?.monitors.get(&id) {
        team.check_use(MONITOR, &id, Some(old)).map_err(refused)?;
        checks::queries(&state, &monitor, user.as_ref()).await?;
        let old = Monitor::read(&old.monitor).ok().and_then(|old| old.input);
        let before = old.as_ref().map_or(&[][..], Input::indices);
        begin(&state, &id, &monitor, before).await?;
    }
    let answer = store::change(&state, move |monitors| {
        let old = monitors.monitors.get(&id).ok_or_else(|| missing(&id))?;
        team.check_use(MONITOR, &id, Some(old))?;
        let owners = team.owners(asked, Some(old))?;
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
        Ok(put(monitors, (&id, version), &monitor, (user, owners)))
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
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["refresh"])?;
    let pretty = render::is_pretty(&query)?;
    let team = Team::of(&state, caller.as_ref());
    team.check().map_err(refused)?;
    let gone = id.clone();
    let removed = store::change(&state, move |monitors| {
        if let Some(old) = monitors.monitors.get(&gone) {
            team.check_use(MONITOR, &gone, Some(old))?;
        }
        if monitors.workflows_with(&gone).next().is_some() {
            return Err(Refusal {
                status: 403,
                cause: ILLEGAL_STATE,
                reason: "Monitor can't be deleted because it is a part of workflow(s)".to_owned(),
            });
        }
        let removed = monitors.monitors.remove(&gone);
        monitors.next += u64::from(removed.is_some());
        Ok(removed)
    })
    .await?;
    let removed = removed
        .ok_or_else(|| IndexError::of(ErrorKind::StatusException, missing(&id).reason))
        .map_err(OpenSearchError::from)?;
    if removed.monitor["monitor_type"] == Kind::Document.name() {
        checks::forget(&state, std::slice::from_ref(&id)).await?;
    }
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
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["version"])?;
    let pretty = render::is_pretty(&query)?;
    let team = Team::of(&state, caller.as_ref());
    team.check().map_err(refused)?;
    let monitors = store::read(&state).await?;
    let stored = monitors.monitors.get(&id);
    let stored = stored.ok_or_else(|| refused(Refusal::status(404, "Monitor not found.")))?;
    team.check_use(MONITOR, &id, Some(stored))
        .map_err(refused)?;
    let mut answer = shown(&id, stored);
    let workflows = monitors.workflows_with(&id);
    let workflows = workflows.map(|(id, workflow)| json!({"id": id, "name": workflow.name}));
    answer["associated_workflows"] = workflows.collect();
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
    caller: Option<Extension<Caller>>,
    uri: Uri,
    query: Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    search(state, caller, uri, query, body).await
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
    caller: Option<Extension<Caller>>,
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
    let mut monitors = store::read(&state).await?;
    let team = Team::of(&state, caller.as_ref());
    monitors.monitors.retain(|_, stored| team.sees(stored));
    monitors.workflows.retain(|_, stored| team.sees(stored));
    let of_monitors = monitors.monitors.iter().map(|(id, stored)| Entry {
        id: id.clone(),
        source: stored.monitor.clone(),
    });
    // They are in the same index in OpenSearch, with `workflow.` before the names of their fields.
    let of_workflows = monitors.workflows.iter().map(|(id, stored)| Entry {
        id: id.clone(),
        source: json!({"workflow": stored.monitor}),
    });
    let entries: Vec<Entry> = of_monitors.chain(of_workflows).collect();
    let (total, page) = MONITORS
        .find(&body, &entries)
        .map_err(|reason| refused(Refusal::bad(reason)))?;
    let hits = page.into_iter().filter_map(|at| {
        let id = &entries[at].id;
        let mut hit = shown(
            id,
            monitors
                .monitors
                .get(id)
                .or_else(|| monitors.workflows.get(id))?,
        );
        let source = hit["monitor"].take();
        hit.as_object_mut()?.remove("monitor");
        hit["_index"] = json!(INDEX);
        hit["_score"] = json!(1.0);
        hit["_source"] = source;
        Some(hit)
    });
    let hits: Vec<Value> = hits.collect();
    Ok(render::json(&edgewit_find::answer(total, &hits), pretty))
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
    let monitors = store::read(&state).await?;
    let stored = monitors.monitors.get(&id).ok_or_else(|| {
        refused(Refusal::status(
            404,
            format!("Can't find monitor with id: {id}"),
        ))
    })?;
    let team = Team::of(&state, caller.as_ref());
    team.check_use(MONITOR, &id, Some(stored))
        .map_err(refused)?;
    let monitor = Monitor::read(&stored.monitor).map_err(refused)?;
    let user = authorized(&state, caller, [&monitor])?;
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
    let on = On {
        node: &state.node,
        engine: &state.engine,
        cluster: state.cluster.as_deref(),
        api: &api,
        user,
        is_dry: params::boolean(query, "dryrun")?.unwrap_or(false),
        shelf: &OF_MONITORS,
    };
    let answer = on
        .monitor(id, monitor)
        .at(end.unwrap_or_else(now_millis))
        .await;
    let answer = answer.map_err(|failed| refused(Refusal::status(failed.status, failed.reason)))?;
    Ok(render::json(&answer, pretty))
}

/// Stores `monitor` as the `version` of `id`, and answers what the API shows.
fn put(
    monitors: &mut Monitors,
    (id, version): (&str, u64),
    monitor: &Monitor,
    (user, owners): (Option<User>, Option<Vec<String>>),
) -> Value {
    let stored = Stored {
        version,
        seq_no: monitors.next,
        monitor: monitor.render(),
        user,
        owners,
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

pub(super) fn refused(refusal: Refusal) -> OpenSearchError {
    refusal.into()
}

/// The parameter `name` as a whole number.
pub(super) fn number(query: &Params, name: &str) -> Result<Option<u64>, OpenSearchError> {
    let parsed = params::last(query, name).map(|text| {
        text.parse().map_err(|_| {
            OpenSearchError::illegal_argument(format!(
                "Failed to parse long parameter [{name}] with value [{text}]"
            ))
        })
    });
    parsed.transpose()
}
