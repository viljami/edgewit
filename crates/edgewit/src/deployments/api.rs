//! `GET /_cluster/deployment[/{deployment_id}]` and `POST /_cluster/deployment/{deployment_id}/{action}` (ADR 0405).

use std::{collections::BTreeMap, sync::Arc};

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_cluster::state::drain::SINCE;
use edgewit_core::{aggs::render::java_double, error::IndexError, search::request};
use serde_json::{Value, json};

use super::Attributes;
use crate::{cluster::Cluster, error::OpenSearchError, node::Node, params, render};

type Params = Query<Vec<(String, String)>>;

/// The body of a drain: the attributes it names, as text. None when it has no object of them.
fn attributes(body: &[u8]) -> Result<Attributes, IndexError> {
    let body = request::body(body)?.map(|body| body.to_value());
    let given = body
        .as_ref()
        .and_then(|body| body["attributes"].as_object());
    let mut attributes = BTreeMap::new();
    for (name, value) in given.into_iter().flatten() {
        let text = match value {
            Value::String(text) => text.clone(),
            Value::Bool(flag) => flag.to_string(),
            Value::Number(number) => match number.as_f64().filter(|_| number.is_f64()) {
                Some(double) => java_double(double),
                None => number.to_string(),
            },
            _ => {
                return Err(IndexError::illegal_argument(format!(
                    "attribute value for key [{name}] must be a text, a number or a boolean"
                )));
            }
        };
        attributes.insert(name.clone(), text);
    }
    Ok(attributes)
}

/// Handles `GET /_cluster/deployment`: every deployment under way.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    get,
    path = "/_cluster/deployment",
    responses((status = 200, description = "The deployments, each with its state and the attributes of its nodes."))
)]
pub async fn all(
    State(node): State<Arc<Node>>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, OpenSearchError> {
    shown(&node, None, &uri, &query)
}

/// Handles `GET /_cluster/deployment/{deployment_id}`: one deployment, or none when it is not under way.
///
/// # Errors
///
/// 400 for an unknown parameter.
#[utoipa::path(
    get,
    path = "/_cluster/deployment/{deployment_id}",
    params(("deployment_id" = String, Path, description = "The name it was started with.")),
    responses((status = 200, description = "The deployment, or no deployment."))
)]
pub async fn one(
    State(node): State<Arc<Node>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
) -> Result<Response, OpenSearchError> {
    shown(&node, Some(&id), &uri, &query)
}

fn shown(
    node: &Node,
    id: Option<&str>,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, OpenSearchError> {
    params::check(uri, query, &[])?;
    let pretty = params::boolean(query, "pretty")?.unwrap_or(false);
    let body = json!({"deployments": node.deployments.shown(id)});
    Ok(render::json(&body, pretty))
}

/// Handles `POST /_cluster/deployment/{deployment_id}/{action}`: `drain` moves the primaries off the nodes with the
/// `attributes` of the body, `finish` lets them come back.
///
/// # Errors
///
/// 400 for another action, a drain without attributes, or one that does not go together with those under way.
#[utoipa::path(
    post,
    path = "/_cluster/deployment/{deployment_id}/{action}",
    params(
        ("deployment_id" = String, Path, description = "A name for the deployment, without `_` in front."),
        ("action" = String, Path, description = "`drain` or `finish`."),
    ),
    responses(
        (status = 200, description = "The deployment is under way, or over."),
        (status = 400, description = "Its attributes are missing, or another deployment has them."),
    )
)]
pub async fn change(
    State(node): State<Arc<Node>>,
    State(cluster): State<Option<Arc<Cluster>>>,
    Path((id, action)): Path<(String, String)>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, OpenSearchError> {
    let is_drain = match action.to_uppercase().as_str() {
        "DRAIN" => true,
        "FINISH" => false,
        _ => {
            return Err(OpenSearchError::illegal_argument(format!(
                "Invalid action [{action}], valid actions are [DRAIN, FINISH]"
            )));
        }
    };
    params::check(&uri, &query, &[])?;
    let pretty = params::boolean(&query, "pretty")?.unwrap_or(false);
    if is_drain {
        let attributes = attributes(&body)?;
        if attributes.is_empty() {
            let reason = "attributes are required for DRAIN state";
            return Err(IndexError::validation(reason).into());
        }
        if let Some(cluster) = &cluster
            && !cluster.state().all_have(SINCE)
        {
            return Err(OpenSearchError::illegal_argument(
                "a node of the cluster runs a version that cannot be drained",
            ));
        }
        node.deployments.start(&id, attributes)?;
    } else {
        node.deployments.finish(&id)?;
    }
    Ok(render::json(&json!({"acknowledged": true}), pretty))
}

#[cfg(test)]
mod tests;
