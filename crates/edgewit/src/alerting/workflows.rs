//! Workflows (ADR 0354), also called composite monitors: `_plugins/_alerting/workflows`.

pub mod alerts;
pub(super) mod run;

use std::collections::BTreeMap;

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::{StatusCode, Uri},
    response::Response,
};
use edgewit_alerting::{
    ILLEGAL_STATE, Refusal, limits,
    monitor::{Kind, Monitor},
    workflow::{self, Workflow},
};
use edgewit_core::id;
use edgewit_security::user::User;
use serde_json::{Value, json};

use super::{
    Params,
    kept::OF_MONITORS,
    monitors::{
        WRITE_PARAMS,
        checks::{self, authorized},
        number,
    },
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

/// The most workflows there can be.
const MAX_WORKFLOWS: usize = 1000;

/// What errors call one.
pub(super) const WORKFLOW: &str = "workflow";

/// Handles `POST /_plugins/_alerting/workflows`: makes a workflow.
///
/// # Errors
///
/// 400 for a workflow that cannot be used, 403 when the user may not search what its monitors do.
#[utoipa::path(
    post,
    path = "/_plugins/_alerting/workflows",
    responses(
        (status = 201, description = "The workflow, with its `_id`."),
        (status = 400, description = "A workflow that cannot be used."),
        (status = 403, description = "None of its monitors is there, or the user may not search their indices.")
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
    let workflow = requested(&state, &body)?;
    limits::get()
        .check_count(&workflow.triggers)
        .map_err(refused)?;
    let mut monitors = store::read(&state).await?;
    monitors.monitors.retain(|_, stored| team.sees(stored));
    let user = checked(&state, caller, (&workflow, &monitors))?;
    let id = id::generate().map_err(|err| refused(Refusal::status(500, err.to_string())))?;
    // So that the job does not run it before it is known where that starts.
    let busy = state.node.alerting.busy(&id);
    let _busy = busy.lock().await;
    begin(&state, &id, (&workflow, &monitors)).await?;
    let answer = store::change(&state, move |monitors| {
        if monitors.workflows.len() >= MAX_WORKFLOWS {
            return Err(Refusal::bad(format!(
                "This request would create more than the allowed workflows [{MAX_WORKFLOWS}]."
            )));
        }
        put(monitors, (&id, 1), &workflow, (user, owners))
    })
    .await?;
    let mut response = render::json(&answer, pretty);
    *response.status_mut() = StatusCode::CREATED;
    Ok(response)
}

/// Handles `PUT /_plugins/_alerting/workflows/{id}`: replaces a workflow, which then searches as this user.
///
/// # Errors
///
/// Those of `POST`; 404 without the id, 409 when it changed since `if_seq_no`.
#[utoipa::path(
    put,
    path = "/_plugins/_alerting/workflows/{id}",
    params(("id" = String, Path, description = "The workflow.")),
    responses(
        (status = 200, description = "The workflow."),
        (status = 404, description = "No such workflow."),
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
    let workflow = requested(&state, &body)?;
    limits::get()
        .check_count(&workflow.triggers)
        .map_err(refused)?;
    let seq_no = number(&query, "if_seq_no")?;
    let primary = number(&query, "if_primary_term")?;
    let busy = state.node.alerting.busy(&id);
    let _busy = busy.lock().await;
    let mut monitors = store::read(&state).await?;
    monitors.monitors.retain(|_, stored| team.sees(stored));
    let user = checked(&state, caller, (&workflow, &monitors))?;
    if let Some(old) = monitors.workflows.get(&id) {
        team.check_use(WORKFLOW, &id, Some(old)).map_err(refused)?;
        begin(&state, &id, (&workflow, &monitors)).await?;
    }
    let answer = store::change(&state, move |monitors| {
        let old = monitors.workflows.get(&id);
        let old = old.ok_or_else(|| {
            Refusal::status(404, format!("Workflow with {id} is not found"))
        })?;
        team.check_use(WORKFLOW, &id, Some(old))?;
        let owners = team.owners(asked, Some(old))?;
        let (is, was) = (old.seq_no, (seq_no.unwrap_or(old.seq_no), primary.unwrap_or(1)));
        if was != (is, 1) {
            return Err(Refusal {
                status: 409,
                cause: "org.opensearch.index.engine.VersionConflictEngineException",
                reason: format!(
                    "[{id}]: version conflict, required seqNo [{}], primary term [{}]. current document has seqNo \
                     [{is}] and primary term [1]",
                    was.0, was.1
                ),
            });
        }
        let version = old.version + 1;
        let workflow = match Workflow::read(&old.monitor) {
            Ok(old) => workflow.replacing(&old),
            Err(_) => workflow,
        };
        put(monitors, (&id, version), &workflow, (user, owners))
    })
    .await?;
    Ok(render::json(&answer, pretty))
}

/// Handles `DELETE /_plugins/_alerting/workflows/{id}`. Its alerts go into the history.
///
/// # Errors
///
/// 404 without the id, 403 when another workflow has one of the monitors that go with it.
#[utoipa::path(
    delete,
    path = "/_plugins/_alerting/workflows/{id}",
    params(
        ("id" = String, Path, description = "The workflow."),
        ("deleteDelegateMonitors" = Option<bool>, Query, description = "Whether its monitors go with it.")
    ),
    responses(
        (status = 200, description = "`_id` and `_version`."),
        (status = 403, description = "Another workflow has one of its monitors."),
        (status = 404, description = "No such workflow.")
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["refresh", "deleteDelegateMonitors"])?;
    let pretty = render::is_pretty(&query)?;
    let team = Team::of(&state, caller.as_ref());
    team.check().map_err(refused)?;
    let with_monitors = params::boolean(&query, "deleteDelegateMonitors")?.unwrap_or(false);
    let gone = id.clone();
    let (removed, readers) = store::change(&state, move |monitors| {
        let removed = monitors.workflows.remove(&gone).ok_or_else(not_found)?;
        if !team.may_use(&removed) {
            let reason = "Not allowed to delete this workflow!";
            return Err(Refusal::status(403, reason));
        }
        monitors.next += 1;
        let workflow = Workflow::read(&removed.monitor);
        let sequence = workflow.iter().flat_map(Workflow::sequence);
        let delegates: Vec<String> = sequence.map(|delegate| delegate.monitor.clone()).collect();
        let mut readers: Vec<String> = delegates
            .iter()
            .map(|one| run::reader(&gone, one))
            .collect();
        if with_monitors {
            let is_kept = |id: &&String| {
                let of_others = monitors
                    .monitors
                    .get(*id)
                    .is_some_and(|one| !team.sees(one));
                of_others || monitors.workflows_with(id).next().is_some()
            };
            let kept = delegates.iter().filter(is_kept);
            let kept: Vec<&str> = kept.map(String::as_str).collect();
            if !kept.is_empty() {
                return Err(Refusal {
                    status: 403,
                    cause: ILLEGAL_STATE,
                    reason: format!("Not allowed to delete {} monitors", kept.join(", ")),
                });
            }
            for delegate in delegates {
                monitors.monitors.remove(&delegate);
                readers.push(delegate);
            }
        }
        Ok((removed, readers))
    })
    .await?;
    checks::forget(&state, &readers).await?;
    let left = with_monitors.then(|| json!([]));
    let answer = json!({"_id": id, "_version": removed.version + 1, "NON_DELETED_MONITORS": left});
    Ok(render::json(&answer, pretty))
}

/// Handles `GET /_plugins/_alerting/workflows/{id}`.
///
/// # Errors
///
/// 404 without the id.
#[utoipa::path(
    get,
    path = "/_plugins/_alerting/workflows/{id}",
    params(("id" = String, Path, description = "The workflow.")),
    responses(
        (status = 200, description = "The workflow."),
        (status = 404, description = "No such workflow.")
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
    let stored = monitors
        .workflows
        .get(&id)
        .ok_or_else(|| refused(not_found()))?;
    team.check_use(WORKFLOW, &id, Some(stored))
        .map_err(refused)?;
    Ok(render::json(&shown(&id, stored), pretty))
}

/// Handles `POST /_plugins/_alerting/workflows/{id}/_execute`: runs a workflow now, with the permissions of this user.
///
/// # Errors
///
/// 404 without the id, 403 when the user may not search what its monitors do.
#[utoipa::path(
    post,
    path = "/_plugins/_alerting/workflows/{id}/_execute",
    params(
        ("id" = String, Path, description = "The workflow."),
        ("dryrun" = Option<bool>, Query, description = "Whether to send and keep nothing.")
    ),
    responses(
        (status = 200, description = "What the monitors and the triggers found, and what was sent."),
        (status = 404, description = "No such workflow.")
    )
)]
pub async fn execute(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["dryrun", "period_end"])?;
    let pretty = render::is_pretty(&query)?;
    let end = number(&query, "period_end")?.and_then(|end| i64::try_from(end).ok());
    let is_dry = params::boolean(&query, "dryrun")?.unwrap_or(false);
    let monitors = store::read(&state).await?;
    let stored = monitors.workflows.get(&id).ok_or_else(|| {
        refused(Refusal::status(
            404,
            format!("Can't find workflow with id: {id}"),
        ))
    })?;
    let team = Team::of(&state, caller.as_ref());
    team.check_use(WORKFLOW, &id, Some(stored))
        .map_err(refused)?;
    let workflow = Workflow::read(&stored.monitor).map_err(OpenSearchError::from)?;
    let user = checked(&state, caller, (&workflow, &monitors))?;
    let busy = state.node.alerting.busy(&id);
    let _busy = busy.lock().await;
    let on = On {
        node: &state.node,
        engine: &state.engine,
        cluster: state.cluster.as_deref(),
        api: &*state.node.alerting.api()?,
        user: user.as_ref(),
        is_dry,
        shelf: &OF_MONITORS,
    };
    let sequence = on.workflow((&id, stored.version), &workflow);
    let answer = sequence.at(end.unwrap_or_else(now_millis)).await;
    let answer = answer.map_err(|failed| refused(Refusal::status(failed.status, failed.reason)))?;
    Ok(render::json(&answer, pretty))
}

/// The workflow in `body`.
fn requested(state: &AppState, body: &[u8]) -> Result<Workflow, OpenSearchError> {
    let body = parse(body)?;
    state.engine.check_since("a workflow", workflow::SINCE)?;
    let mut without_id = None;
    let workflow = Workflow::parse(&body, now_millis(), &mut || {
        id::generate().unwrap_or_else(|err| {
            without_id = Some(err.to_string());
            String::new()
        })
    });
    if let Some(reason) = without_id {
        return Err(refused(Refusal::status(500, reason)));
    }
    Ok(workflow?)
}

/// The caller, who has to be allowed to search what the monitors of `workflow` do. None when security is off.
fn checked(
    state: &AppState,
    caller: Option<Extension<Caller>>,
    (workflow, stored): (&Workflow, &Monitors),
) -> Result<Option<User>, OpenSearchError> {
    let monitors = monitors_of(workflow, stored);
    workflow.check(&monitors).map_err(refused)?;
    authorized(state, caller, monitors.values())
}

/// The monitors of `workflow` that are there, by their ids.
fn monitors_of(workflow: &Workflow, stored: &Monitors) -> BTreeMap<String, Monitor> {
    let sequence = workflow.sequence().into_iter();
    let monitors = sequence.filter_map(|delegate| {
        let stored = stored.monitors.get(&delegate.monitor)?;
        let monitor = Monitor::read(&stored.monitor).ok()?;
        Some((delegate.monitor.clone(), monitor))
    });
    monitors.collect()
}

/// Notes from where on the document-level monitors of the workflow `id` look at their indices, unless they already do.
async fn begin(
    state: &AppState,
    id: &str,
    (workflow, stored): (&Workflow, &Monitors),
) -> Result<(), OpenSearchError> {
    for (delegate, monitor) in monitors_of(workflow, stored) {
        if monitor.kind == Kind::Document {
            checks::begin(state, &run::reader(id, &delegate), &monitor, &[]).await?;
        }
    }
    Ok(())
}

/// Stores `workflow` as the `version` of `id`, and answers what the API shows.
fn put(
    monitors: &mut Monitors,
    (id, version): (&str, u64),
    workflow: &Workflow,
    (user, owners): (Option<User>, Option<Vec<String>>),
) -> Result<Value, Refusal> {
    // Again, now that nobody else changes them.
    workflow.check(&monitors_of(workflow, monitors))?;
    let stored = Stored {
        version,
        seq_no: monitors.next,
        monitor: workflow.render(),
        user,
        owners,
    };
    monitors.next += 1;
    let answer = shown(id, &stored);
    monitors.workflows.insert(id.to_owned(), stored);
    Ok(answer)
}

fn shown(id: &str, stored: &Stored) -> Value {
    json!({
        "_id": id,
        "_version": stored.version,
        "_seq_no": stored.seq_no,
        "_primary_term": 1,
        "workflow": stored.monitor,
    })
}

fn not_found() -> Refusal {
    Refusal::status(404, "Workflow not found.")
}

fn refused(refusal: Refusal) -> OpenSearchError {
    refusal.into()
}
