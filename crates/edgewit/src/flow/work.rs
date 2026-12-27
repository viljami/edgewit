//! Carrying workflows out and taking away what they made: `…/workflow/{id}/_provision` and `…/_deprovision`.

use std::{collections::HashSet, sync::Arc, time::Duration};

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_flow::{
    Refusal, act, change, check,
    inputs::Outputs,
    template::{PROVISION, Template},
    workflow::{Texts, Workflow},
};
use edgewit_security::Subject;
use serde_json::{Value, json};

use super::{
    Asker, MOST_STEPS, Params, answer, check_on, number, refused, remove, run::Run, store, waits,
};
use crate::{params, render, security::Caller, state::AppState};

/// The parameter that says how long a request waits.
pub(super) const WAIT: &str = "wait_for_completion_timeout";

/// Who has a workflow carried out, and how.
pub(super) struct Asked {
    caller: Option<Arc<Subject>>,
    pub waits: Option<Duration>,
    /// What fills in the template.
    pub params: Texts,
}

impl Asked {
    pub fn new(caller: Option<Extension<Caller>>, waits: Option<Duration>) -> Self {
        Self {
            caller: caller.map(|Extension(caller)| caller.0),
            waits,
            params: Texts::new(),
        }
    }
}

/// The workflow of `template` that sets things up.
fn workflow<'a>(id: &str, template: &'a Template) -> Result<&'a Workflow, Refusal> {
    template.workflows.get(PROVISION).ok_or_else(|| {
        Refusal::bad(format!(
            "The template of the workflow {id} has no workflow with the name {PROVISION}"
        ))
    })
}

/// Lets `run` go on beside the requests, and answers with the state that it has when it is over, or when the request does not
/// wait any longer.
async fn begun(state: &AppState, run: Run, waits: Option<Duration>) -> Result<Value, Refusal> {
    let id = run.id.clone();
    let done = tokio::spawn(run.go());
    let Some(waits) = waits else {
        return Ok(json!({"workflow_id": id}));
    };
    match tokio::time::timeout(waits, done).await {
        Ok(Ok(done)) => done?,
        Ok(Err(_)) => return Err(Refusal::new(500, "The workflow was stopped")),
        Err(_) => {}
    }
    Ok(store::read(state).await?.state(&id)?.show(&id, false))
}

/// Carries the workflow `id` out.
///
/// # Errors
///
/// It cannot be, or it was already; what a step answers that fails while the request waits.
pub(super) async fn provisioned(
    state: &AppState,
    id: &str,
    asked: Asked,
) -> Result<Value, Refusal> {
    let api = Asker::new(state, asked.caller.as_ref())?;
    let most = number(&state.node, MOST_STEPS);
    let kept = id.to_owned();
    let node = Arc::clone(&state.node);
    let (workflow, planned) = store::change(state, move |registry, now| {
        let workflow = workflow(&kept, registry.template(&kept)?)?.clone();
        let planned = check::plan(&workflow, &kept, most)?;
        registry.begin(&kept, now)?;
        node.flows.running().insert(kept);
        Ok((workflow, planned))
    })
    .await?;
    let run = Run {
        state: state.clone(),
        api,
        id: id.to_owned(),
        workflow,
        planned,
        outputs: Outputs::new(),
        params: asked.params,
    };
    begun(state, run, asked.waits).await
}

/// Does what is new in `template` for the workflow `id`, which was carried out with another one.
///
/// # Errors
///
/// It was not, something changed that cannot, or what a step answers that fails while the request waits.
pub(super) async fn reprovisioned(
    state: &AppState,
    id: &str,
    template: Template,
    asked: Asked,
) -> Result<Value, Refusal> {
    let api = Asker::new(state, asked.caller.as_ref())?;
    let most = number(&state.node, MOST_STEPS);
    let kept = id.to_owned();
    let node = Arc::clone(&state.node);
    let (new, again) = store::change(state, move |registry, now| {
        let (old, resources) = registry.done(&kept)?;
        let new = workflow(&kept, &template)?.clone();
        let planned = check::plan(&new, &kept, most)?;
        let again = change::again(planned, workflow(&kept, old)?, resources)?;
        registry.begin_again(&kept, template, now)?;
        node.flows.running().insert(kept);
        Ok((new, again))
    })
    .await?;
    let run = Run {
        state: state.clone(),
        api,
        id: id.to_owned(),
        workflow: new,
        planned: again.planned,
        outputs: again.kept,
        params: asked.params,
    };
    begun(state, run, asked.waits).await
}

/// Handles `POST /_plugins/_flow_framework/workflow/{id}/_provision`: carries a workflow out. What the body has, and all
/// parameters but `wait_for_completion_timeout`, fill in the `${{ }}` of its template.
///
/// # Errors
///
/// 400 for a workflow that was carried out already or cannot be, 404 without it, and what a step answers that fails while the
/// request waits.
#[utoipa::path(
    post,
    path = "/_plugins/_flow_framework/workflow/{id}/_provision",
    params(
        ("id" = String, Path, description = "The workflow."),
        ("wait_for_completion_timeout" = Option<String>, Query, description = "How long to wait for the steps, such as `30s`.")
    ),
    responses(
        (status = 202, description = "Its steps are carried out, or were when the request waited for them."),
        (status = 400, description = "It cannot be carried out."),
        (status = 404, description = "No such workflow.")
    )
)]
pub async fn provision(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    Query(query): Query<Params>,
    body: Bytes,
) -> Result<Response, Response> {
    const OTHERS: [&str; 5] = ["pretty", WAIT, "error_trace", "filter_path", "human"];
    let pretty = render::is_pretty(&query)?;
    let mut asked = Asked::new(caller, waits(&query)?);
    let params = query.into_iter();
    let params = params.filter(|(name, _)| !OTHERS.contains(&name.as_str()));
    let done = async {
        check_on(&state.node)?;
        let body = (!body.is_empty()).then(|| serde_json::from_slice(&body).unwrap_or_default());
        asked.params = act::params(params.collect(), body.as_ref())?;
        provisioned(&state, &id, asked).await
    };
    let done = done.await.map_err(|refusal| refused(&refusal, pretty))?;
    Ok(answer(202, &done, pretty))
}

/// Handles `POST /_plugins/_flow_framework/workflow/{id}/_deprovision`: takes away what a workflow made. Indices and pipelines
/// are only deleted when `allow_delete` names them.
///
/// # Errors
///
/// 403 when only things are left that `allow_delete` does not name, 404 without the workflow.
#[utoipa::path(
    post,
    path = "/_plugins/_flow_framework/workflow/{id}/_deprovision",
    params(
        ("id" = String, Path, description = "The workflow."),
        ("allow_delete" = Option<String>, Query, description = "The indices and pipelines that may be deleted, separated by commas.")
    ),
    responses(
        (status = 200, description = "Nothing that it made is left."),
        (status = 202, description = "Something could not be removed."),
        (status = 403, description = "Something is left that `allow_delete` does not name."),
        (status = 404, description = "No such workflow.")
    )
)]
pub async fn deprovision(
    State(state): State<AppState>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Query<Params>,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["allow_delete"])?;
    let pretty = render::is_pretty(&query)?;
    let allowed = params::last(&query, "allow_delete").unwrap_or_default();
    let allowed: HashSet<String> = allowed.split(',').map(|id| id.trim().to_owned()).collect();
    let done = async {
        check_on(&state.node)?;
        let caller = caller.map(|Extension(caller)| caller.0);
        let asker = Asker::new(&state, caller.as_ref())?;
        // It goes on when the client goes away.
        let removed = tokio::spawn(remove::all(state.clone(), asker, id.clone(), allowed));
        let stopped = |_| Refusal::new(500, "The removal was stopped");
        removed.await.map_err(stopped)??;
        Ok(json!({"workflow_id": id}))
    };
    let done = done.await.map_err(|refusal| refused(&refusal, pretty))?;
    Ok(render::json(&done, pretty))
}
