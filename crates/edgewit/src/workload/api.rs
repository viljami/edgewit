//! `_wlm/workload_group`: makes, changes, shows and removes the groups.
//! <https://docs.opensearch.org/3.10/tuning-your-cluster/availability-and-recovery/workload-management/workload-group-lifecycle-api/>

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{
    error::{ErrorKind, IndexError},
    id,
    search::now,
};
use edgewit_workload::{asked::Asked, group::Group};
use serde_json::{Value, json};

use super::settings::{MODE, MOST, Mode};
use crate::{
    error::OpenSearchError, indices::blocking, node::Node, params, render, state::AppState,
};

type Params = Query<Vec<(String, String)>>;

/// The parameters of a request that removes a group.
const DELETE_PARAMS: &[&str] = &["timeout", "cluster_manager_timeout", "master_timeout"];

/// Refuses the change `what` unless groups are turned on.
fn check_mode(node: &Node, what: &str) -> Result<(), IndexError> {
    if Mode::of(&node.settings) == Mode::Enabled {
        return Ok(());
    }
    let reason = format!(
        "Cannot {what} because workload management mode is disabled or monitor_only.To enable this feature, set \
         [{MODE}] to 'enabled' in cluster settings."
    );
    Err(IndexError::of(ErrorKind::IllegalStateException, reason))
}

/// `body`, which must be there.
pub(super) fn body(body: &[u8]) -> Result<Value, IndexError> {
    if body.trim_ascii().is_empty() {
        return Err(IndexError::parse("request body is required"));
    }
    serde_json::from_slice(body)
        .map_err(|err| IndexError::of(ErrorKind::JsonParseException, err.to_string()))
}

/// What `body` asks for.
fn read(sent: &[u8]) -> Result<Asked, IndexError> {
    Asked::read(&body(sent)?)
}

async fn create(
    state: AppState,
    (uri, query): (Uri, Vec<(String, String)>),
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let node = state.node;
    let made = blocking(move || {
        check_mode(&node, "create_workload_group")?;
        let asked = read(&body)?;
        let most = node.settings.value(MOST).parse().unwrap_or(100);
        let id = id::generate()?;
        let change =
            |kept: &mut super::state::Kept| kept.groups.create(asked, (id, now()), most).cloned();
        node.workload.change(change)
    });
    Ok(render::json(&json!(made.await?), pretty))
}

async fn update(
    state: AppState,
    name: String,
    (uri, query): (Uri, Vec<(String, String)>),
    body: Bytes,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let pretty = render::is_pretty(&query)?;
    let node = state.node;
    let changed = blocking(move || {
        check_mode(&node, "update_workload_group")?;
        let asked = read(&body)?;
        let change =
            |kept: &mut super::state::Kept| kept.groups.update(&name, asked, now()).cloned();
        node.workload.change(change)
    });
    Ok(render::json(&json!(changed.await?), pretty))
}

/// Handles `PUT /_wlm/workload_group`: makes a group of searches that share limits.
///
/// # Errors
///
/// 400 for a body that cannot be read or a name that is taken, 500 while `wlm.workload_group.mode` is not `enabled`.
#[utoipa::path(
    put,
    path = "/_wlm/workload_group",
    responses(
        (status = 200, description = "The group, with the `_id` for the header `workloadGroupId` of its searches."),
        (status = 400, description = "A body that cannot be read, a name that is taken, or limits that add up to more than the node has.")
    )
)]
pub async fn put_new(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    create(state, (uri, query), body).await
}

/// Handles `POST /_wlm/workload_group`, the same as `PUT`.
///
/// # Errors
///
/// As [`put_new`].
#[utoipa::path(
    post,
    path = "/_wlm/workload_group",
    responses((status = 200, description = "The group, as `PUT` answers it."))
)]
pub async fn post_new(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    create(state, (uri, query), body).await
}

/// Handles `PUT /_wlm/workload_group/{name}`: changes what the body names.
///
/// # Errors
///
/// 404 without the group, and those of [`put_new`].
#[utoipa::path(
    put,
    path = "/_wlm/workload_group/{name}",
    params(("name" = String, Path, description = "The name of a group.")),
    responses(
        (status = 200, description = "The changed group."),
        (status = 404, description = "There is no such group.")
    )
)]
pub async fn put(
    State(state): State<AppState>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    update(state, name, (uri, query), body).await
}

/// Handles `POST /_wlm/workload_group/{name}`, the same as `PUT`.
///
/// # Errors
///
/// As [`put`].
#[utoipa::path(
    post,
    path = "/_wlm/workload_group/{name}",
    params(("name" = String, Path, description = "The name of a group.")),
    responses((status = 200, description = "The changed group, as `PUT` answers it."))
)]
pub async fn post(
    State(state): State<AppState>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    update(state, name, (uri, query), body).await
}

/// Handles `GET /_wlm/workload_group`.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    get,
    path = "/_wlm/workload_group",
    responses((status = 200, description = "`workload_groups`: every group."))
)]
pub async fn list(
    State(state): State<AppState>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let kept = state.node.workload.kept();
    let groups: Vec<&Group> = kept.groups.iter().collect();
    Ok(render::json(
        &json!({"workload_groups": groups}),
        render::is_pretty(&query)?,
    ))
}

/// Handles `GET /_wlm/workload_group/{name}`.
///
/// # Errors
///
/// 404 without the group, 400 for a name that no group can have.
#[utoipa::path(
    get,
    path = "/_wlm/workload_group/{name}",
    params(("name" = String, Path, description = "The name of a group.")),
    responses(
        (status = 200, description = "`workload_groups`: the group."),
        (status = 404, description = "There is no such group.")
    )
)]
pub async fn get(
    State(state): State<AppState>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(&uri, &query, &[])?;
    let kept = state.node.workload.kept();
    let group = kept.groups.named(&name).map_err(OpenSearchError::from)?;
    Ok(render::json(
        &json!({"workload_groups": [group]}),
        render::is_pretty(&query)?,
    ))
}

/// Handles `DELETE /_wlm/workload_group/{name}`. Searches that name it count as those without a group from then on.
///
/// # Errors
///
/// 404 without the group, 500 while rules name it or `wlm.workload_group.mode` is not `enabled`.
#[utoipa::path(
    delete,
    path = "/_wlm/workload_group/{name}",
    params(("name" = String, Path, description = "The name of a group.")),
    responses(
        (status = 200, description = "`acknowledged`."),
        (status = 404, description = "There is no such group.")
    )
)]
pub async fn delete(
    State(state): State<AppState>,
    Path(name): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, Response> {
    params::check(&uri, &query, DELETE_PARAMS)?;
    params::time_value(&query, "timeout")?;
    let pretty = render::is_pretty(&query)?;
    let node = state.node;
    blocking(move || {
        check_mode(&node, "delete_workload_group")?;
        node.workload.change(|kept| {
            let id = &kept.groups.named(&name)?.id;
            kept.rules.check_unused(&name, id)?;
            kept.groups.delete(&name)
        })
    })
    .await?;
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}
