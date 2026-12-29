//! OpenSearch's Index State Management API, `_plugins/_ism` (ADR 0016): policies, and putting indices under them.
//! Policies run in the background (`main`'s ISM scheduler).
//! <https://docs.opensearch.org/3.10/im-plugin/ism/api/>

use std::sync::Arc;

use axum::{
    Extension,
    body::Bytes,
    extract::{Path, Query, State},
    http::{StatusCode, Uri},
    response::{IntoResponse, Response},
};
use edgewit_core::{
    engine::Engine,
    ism::{
        ActionKind, Policy,
        change::{Request, start_state},
        filter::Filter,
        indices, rules,
        run::simulate,
    },
    search::{now, request},
};
use edgewit_transform::definition::Definition;
use serde_json::{Map, Value, json};

pub mod history;
pub mod nameless;
pub mod teams;

use teams::{Keeper, owners};

use crate::{
    error::OpenSearchError, indices::blocking, params, render, rollups::answer, security::Caller,
};

/// Handles `PUT /_plugins/_ism/policies/{id}`: creates a policy, or replaces it with `if_seq_no` and
/// `if_primary_term`.
///
/// # Errors
///
/// 400 for a refused policy, 409 for a version conflict.
#[utoipa::path(
    put,
    path = "/_plugins/_ism/policies/{id}",
    params(("id" = String, Path, description = "The policy id.")),
    responses(
        (status = 201, description = "The policy was created.", content_type = "application/json"),
        (status = 200, description = "The policy was replaced.", content_type = "application/json"),
        (status = 400, description = "A refused policy."),
        (status = 409, description = "A version conflict."),
    )
)]
pub async fn put_policy(
    State(engine): State<Arc<Engine>>,
    caller: Option<Extension<Caller>>,
    Path(id): Path<String>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &["if_seq_no", "if_primary_term"])?;
    let pretty = render::is_pretty(&query)?;
    let if_seq_no = params::last(&query, "if_seq_no")
        .map(|value| {
            value.parse::<u64>().map_err(|_| {
                OpenSearchError::from(edgewit_core::error::IndexError::number_format(value))
            })
        })
        .transpose()?;
    let mut policy = read(&id, &body)?;
    if let Some(refused) = not_allowed(&policy) {
        return Ok(refused);
    }
    policy.user = caller.map(|caller| json!(caller.0.0.user));
    let (entry, created) = blocking(move || {
        keeper.check()?;
        if if_seq_no.is_some() {
            keeper.check_policy(&engine, &id)?;
        }
        engine.check_policy(&policy)?;
        engine.ism().put(policy, if_seq_no)
    })
    .await?;
    let mut response = render::json(&entry.render_put(), pretty);
    if created {
        *response.status_mut() = StatusCode::CREATED;
    }
    Ok(response)
}

/// The refusal of a policy with actions that [`rules::ACTIONS`] leaves out: a line of text, as in OpenSearch.
fn not_allowed(policy: &Policy) -> Option<Response> {
    let rules = rules::get();
    let mut names = Vec::new();
    for action in policy.states.iter().flat_map(|state| &state.actions) {
        let name = action.name();
        if !rules.allows(name) && !names.contains(&name) {
            names.push(name);
        }
    }
    let why = format!(
        "You have actions that are not allowed in your policy [{}]",
        names.join(", ")
    );
    (!names.is_empty()).then(|| (StatusCode::FORBIDDEN, why).into_response())
}

/// The policy that `body` describes, its transforms checked.
fn read(id: &str, body: &[u8]) -> Result<Policy, OpenSearchError> {
    let mut policy = Policy::parse(id, body, now())?;
    complete_all(&mut policy)?;
    Ok(policy)
}

fn complete_all(policy: &mut Policy) -> Result<(), OpenSearchError> {
    let actions = policy
        .states
        .iter_mut()
        .flat_map(|state| &mut state.actions);
    for action in actions {
        if let ActionKind::Transform(transform) = &mut action.kind {
            complete(transform)?;
        }
    }
    Ok(())
}

/// Checks the job of a transform action, and writes it as OpenSearch shows it.
fn complete(transform: &mut Value) -> Result<(), OpenSearchError> {
    let mut whole = transform.clone();
    // The indices are known only when the action runs.
    whole["source_index"] = json!("source");
    whole["target_index"] = json!("target");
    whole["schedule"] = json!({"interval": {"start_time": 0, "period": 1, "unit": "Minutes"}});
    let definition = Definition::parse(&json!({"transform": whole}), 0)?;
    let mut asked = Map::new();
    for (key, given) in [
        ("query", "data_selection_query"),
        ("aggregations", "aggregations"),
    ] {
        if let Some(value) = transform.get(given) {
            asked.insert(key.to_owned(), value.clone());
        }
    }
    let asked = Value::Object(asked);
    let asked = request::body(asked.to_string().as_bytes())?;
    request::search(asked.as_ref(), None, None)?;
    let mut shown = definition.render("", None, (0, None));
    for key in ["data_selection_query", "groups", "aggregations"] {
        transform[key] = shown[key].take();
    }
    Ok(())
}

/// Handles `GET /_plugins/_ism/policies/{id}`.
///
/// # Errors
///
/// 404 `status_exception` for a missing policy.
#[utoipa::path(
    get,
    path = "/_plugins/_ism/policies/{id}",
    params(("id" = String, Path, description = "The policy id.")),
    responses((status = 200, description = "The policy.", content_type = "application/json"))
)]
pub async fn get_policy(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(&uri, &query, &[], move || {
        let entry = engine.ism().get(&id)?;
        keeper.check_policy(&engine, &id)?;
        Ok(entry.render(true))
    })
    .await
}

/// Handles `GET /_plugins/_ism/policies`: every policy, by id.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    get,
    path = "/_plugins/_ism/policies",
    responses((status = 200, description = "Every policy.", content_type = "application/json"))
)]
pub async fn list_policies(
    State(engine): State<Arc<Engine>>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    let allowed = ["queryString", "from", "size", "sortField", "sortOrder"];
    answer(&uri, &query, &allowed, move || {
        let policies: Vec<Value> = engine
            .ism()
            .list()?
            .iter()
            .filter(|entry| keeper.may_use(owners(&entry.policy).as_deref()))
            .map(|entry| entry.render(false))
            .collect();
        Ok(json!({"policies": policies, "total_policies": policies.len()}))
    })
    .await
}

/// Handles `DELETE /_plugins/_ism/policies/{id}`. Indices it manages keep running their copy, as in OpenSearch.
///
/// # Errors
///
/// 404 `status_exception` for a missing policy.
#[utoipa::path(
    delete,
    path = "/_plugins/_ism/policies/{id}",
    params(("id" = String, Path, description = "The policy id.")),
    responses((status = 200, description = "The policy was deleted.", content_type = "application/json"))
)]
pub async fn delete_policy(
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(&uri, &query, &["refresh"], move || {
        keeper.check_policy(&engine, &id)?;
        let (version, seq_no) = engine.ism().delete(&id)?;
        Ok(json!({
            "_index": ".opendistro-ism-config",
            "_id": id,
            "_version": version,
            "result": "deleted",
            "forced_refresh": true,
            "_shards": {"total": 2, "successful": 1, "failed": 0},
            "_seq_no": seq_no,
            "_primary_term": 1,
        }))
    })
    .await
}

/// Handles `POST /_plugins/_ism/add/{index}`: puts the indices under a policy.
///
/// # Errors
///
/// 404 `status_exception` for a missing policy.
#[utoipa::path(
    post,
    path = "/_plugins/_ism/add/{index}",
    params(("index" = String, Path, description = "Indices, aliases or globs.")),
    responses((status = 200, description = "What changed.", content_type = "application/json"))
)]
pub async fn add(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    answer(&uri, &query, &[], move || {
        let policy_id = indices::policy_id(&body)?;
        keeper.check()?;
        keeper.check_policy(&engine, &policy_id)?;
        indices::add(&engine, &index, &policy_id).map(|changed| changed.render())
    })
    .await
}

/// Handles `POST /_plugins/_ism/remove/{index}`: takes the indices out of ISM.
///
/// # Errors
///
/// 404 `index_not_found_exception` for a missing concrete index.
#[utoipa::path(
    post,
    path = "/_plugins/_ism/remove/{index}",
    params(("index" = String, Path, description = "Indices, aliases or globs.")),
    responses((status = 200, description = "What changed.", content_type = "application/json"))
)]
pub async fn remove(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(&uri, &query, &[], move || {
        indices::remove(&engine, &index).map(|changed| changed.render())
    })
    .await
}

/// Handles `POST /_plugins/_ism/change_policy/{index}`: gives the indices another policy, or the newest version of
/// theirs. Its jobs then have the permissions of who asks for the change.
///
/// # Errors
///
/// 404 `status_exception` for a missing policy, 400 for a body that the plugin refuses.
#[utoipa::path(
    post,
    path = "/_plugins/_ism/change_policy/{index}",
    params(("index" = String, Path, description = "Indices, aliases or globs.")),
    responses((status = 200, description = "What changed.", content_type = "application/json"))
)]
pub async fn change_policy(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    caller: Option<Extension<Caller>>,
    body: Bytes,
) -> Result<Response, Response> {
    let user = caller.map(|caller| json!(caller.0.0.user));
    answer(&uri, &query, &[], move || {
        let request = Request::parse(&body, user)?;
        keeper.check()?;
        keeper.check_policy(&engine, &request.change.policy_id)?;
        indices::change_policy(&engine, &index, &request).map(|changed| changed.render())
    })
    .await
}

/// Handles `POST /_plugins/_ism/retry/{index}`: lets policies that have failed go on.
///
/// # Errors
///
/// 404 `index_not_found_exception` for a missing concrete index.
#[utoipa::path(
    post,
    path = "/_plugins/_ism/retry/{index}",
    params(("index" = String, Path, description = "Indices, aliases or globs.")),
    responses((status = 200, description = "What changed.", content_type = "application/json"))
)]
pub async fn retry(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    answer(&uri, &query, &[], move || {
        let state = start_state(&body)?;
        indices::retry(&engine, &index, state.as_deref()).map(|changed| changed.render())
    })
    .await
}

/// Handles `POST /_plugins/_ism/simulate`: what a stored policy, or the one in the body, would do next with indices.
///
/// # Errors
///
/// 400 for a refused policy, and unless there is exactly one policy and an index; 404 for a missing policy.
#[utoipa::path(
    post,
    path = "/_plugins/_ism/simulate",
    responses((status = 200, description = "The state, action and transitions of each index.", content_type = "application/json"))
)]
pub async fn simulate(
    State(engine): State<Arc<Engine>>,
    keeper: Keeper,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    let at = now();
    let mut request = simulate::Request::parse(&body, at).map_err(OpenSearchError::from)?;
    if let Some(policy) = &mut request.policy {
        complete_all(policy)?;
    }
    answer(&uri, &query, &[], move || {
        if let Some(id) = &request.policy_id {
            keeper.check_policy(&engine, id)?;
        }
        simulate::simulate(&engine, &request, at)
    })
    .await
}

fn show_policy(query: &[(String, String)]) -> Result<bool, OpenSearchError> {
    Ok(params::boolean(query, "show_policy")?.unwrap_or(false))
}

/// Handles `GET /_plugins/_ism/explain`: every managed index.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    get,
    path = "/_plugins/_ism/explain",
    responses((status = 200, description = "Where each managed index is.", content_type = "application/json"))
)]
pub async fn explain_all(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    let show = show_policy(&query)?;
    answer(&uri, &query, &["show_policy"], move || {
        indices::explain(&engine, None, show, &Filter::default())
    })
    .await
}

/// Handles `GET /_plugins/_ism/explain/{index}`: where each index is in its policy.
///
/// # Errors
///
/// 400 `action_request_validation_exception` for a missing concrete index.
#[utoipa::path(
    get,
    path = "/_plugins/_ism/explain/{index}",
    params(("index" = String, Path, description = "Indices, aliases or globs.")),
    responses((status = 200, description = "Where each index is.", content_type = "application/json"))
)]
pub async fn explain(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    let show = show_policy(&query)?;
    answer(&uri, &query, &["show_policy"], move || {
        indices::explain(&engine, Some(&index), show, &Filter::default())
    })
    .await
}

/// Handles `POST /_plugins/_ism/explain`: the managed indices that the body's `filter` keeps.
///
/// # Errors
///
/// 400 for an unknown parameter or a refused body.
#[utoipa::path(
    post,
    path = "/_plugins/_ism/explain",
    responses((status = 200, description = "Where each of these indices is.", content_type = "application/json"))
)]
pub async fn explain_all_kept(
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    explain_kept(engine, (&uri, &query), None, &body).await
}

/// Handles `POST /_plugins/_ism/explain/{index}`: as `GET`, without the managed indices that the body's `filter` leaves
/// out.
///
/// # Errors
///
/// As `GET`, and 400 for a refused body.
#[utoipa::path(
    post,
    path = "/_plugins/_ism/explain/{index}",
    params(("index" = String, Path, description = "Indices, aliases or globs.")),
    responses((status = 200, description = "Where each index is.", content_type = "application/json"))
)]
pub async fn explain_some_kept(
    State(engine): State<Arc<Engine>>,
    Path(index): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    explain_kept(engine, (&uri, &query), Some(index), &body).await
}

async fn explain_kept(
    engine: Arc<Engine>,
    (uri, query): (&Uri, &[(String, String)]),
    index: Option<String>,
    body: &[u8],
) -> Result<Response, Response> {
    let filter = Filter::parse(body).map_err(OpenSearchError::from)?;
    let show = show_policy(query)?;
    answer(uri, query, &["show_policy"], move || {
        indices::explain(&engine, index.as_deref(), show, &filter)
    })
    .await
}

#[cfg(test)]
mod tests;
