//! `POST /_nodes[/{node_id}]/reload_secure_settings` (ADR 0397). Edgewit has no keystore: it reads a password file each
//! time it needs the password, so a changed one counts without this, and there is nothing to reload.
//! <https://docs.opensearch.org/3.10/api-reference/nodes-apis/nodes-reload-secure/>

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{error::IndexError, json_tree, suggest};
use serde_json::{Value, json};

use crate::{error::OpenSearchError, node::Node, params, render};

/// The parser of the body in errors.
const PARSER: &str = "reload_secure_settings";

const PASSWORD: &str = "secure_settings_password";

/// Handles `POST /_nodes/reload_secure_settings`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or a body that is no object with a `secure_settings_password`.
#[utoipa::path(
    post,
    path = "/_nodes/reload_secure_settings",
    request_body(content = String, description = "`secure_settings_password`, the password of a keystore."),
    responses((status = 200, description = "Every node, each with why it could not reload its secrets."))
)]
pub async fn all(
    State(node): State<Arc<Node>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    answer(&node, "_all", &uri, &query, &body)
}

/// Handles `POST /_nodes/{node_id}/reload_secure_settings`.
///
/// # Errors
///
/// As [`all`].
#[utoipa::path(
    post,
    path = "/_nodes/{node_id}/reload_secure_settings",
    params(("node_id" = String, Path, description = "Node ids, names or patterns.")),
    request_body(content = String, description = "`secure_settings_password`, the password of a keystore."),
    responses((status = 200, description = "The matching nodes, each with why it could not reload its secrets."))
)]
pub async fn of_nodes(
    State(node): State<Arc<Node>>,
    Path(nodes): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    answer(&node, &nodes, &uri, &query, &body)
}

fn answer(
    node: &Node,
    nodes: &str,
    uri: &Uri,
    query: &[(String, String)],
    body: &[u8],
) -> Result<Response, Response> {
    params::check(uri, query, &["timeout"])?;
    super::timeout(query, "NodesReloadSecureSettingsRequest")?;
    let pretty = render::is_pretty(query)?;
    let password = password(body).map_err(OpenSearchError::from)?;
    let mut entry = json!({"name": node.name});
    if !password.is_empty() {
        entry["reload_exception"] = wrong_password();
    }
    Ok(render::json(
        &super::of_this_node(node, nodes, entry),
        pretty,
    ))
}

/// What OpenSearch says of a password for a keystore that has none.
fn wrong_password() -> Value {
    json!({"type": "security_exception", "reason": "Provided keystore password was incorrect"})
}

/// The `secure_settings_password` of `body`, empty without one.
fn password(body: &[u8]) -> Result<String, IndexError> {
    if body.is_empty() {
        return Ok(String::new());
    }
    let node = json_tree::parse(&String::from_utf8_lossy(body)).map_err(IndexError::parse)?;
    let Some(fields) = node.fields() else {
        let what = format!("Expected START_OBJECT but was: {}", node.token());
        return Err(IndexError::x_content(node.pos, PARSER, &what, None));
    };
    let mut password = String::new();
    for field in fields {
        if field.name != PASSWORD {
            return Err(suggest::unknown_among(PARSER, field, &[PASSWORD]));
        }
        let Some(given) = field.value.as_str() else {
            let token = field.value.token();
            let what = format!("{PASSWORD} doesn't support values of type: {token}");
            return Err(IndexError::x_content(field.value.pos, PARSER, &what, None));
        };
        given.clone_into(&mut password);
    }
    Ok(password)
}

#[cfg(test)]
mod tests;
