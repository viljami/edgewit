//! `PUT /_plugins/_query/settings`: the cluster settings of SQL and PPL, without the right to change others (ADR 0402).
//! <https://docs.opensearch.org/3.10/search-plugins/sql/settings/>

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{error::IndexError, sql::SqlError};
use serde_json::{Map, Value, json};

use crate::{
    cluster_settings::{self, flatten},
    error::OpenSearchError,
    node::Node,
};

/// Whether statements of SQL, and of PPL, are answered.
pub const SQL_ENABLED: &str = "plugins.sql.enabled";
pub const PPL_ENABLED: &str = "plugins.ppl.enabled";

/// What the names of the settings start with that the request may change; it passes over others, as OpenSearch does.
const TAKEN: &[&str] = &[
    "plugins.sql.",
    "plugins.ppl.",
    "plugins.query.",
    "plugins.calcite.",
];
const LEFT: &[&str] = &["plugins.query.executionengine", "plugins.query.datasources"];

/// Handles `PUT /_plugins/_query/settings`.
///
/// # Errors
///
/// Those of `PUT /_cluster/settings`, and a 400 when no setting of SQL or PPL is named.
#[utoipa::path(
    put,
    path = "/_plugins/_query/settings",
    responses(
        (status = 200, description = "The settings were changed."),
        (status = 400, description = "No setting of SQL or PPL, an unknown one or a refused value."),
    )
)]
pub async fn put(
    node: State<Arc<Node>>,
    uri: Uri,
    query: Query<Vec<(String, String)>>,
    body: Bytes,
) -> Result<Response, Response> {
    if body.is_empty() {
        let missing = IndexError::parse("request body is required");
        return Err(OpenSearchError::from(missing).into());
    }
    let body = match serde_json::from_slice::<Value>(&body) {
        Ok(sent) => Bytes::from(own(&sent).to_string()),
        Err(_) => body,
    };
    cluster_settings::put(node, uri, query, body).await
}

/// The settings of SQL and PPL in `sent`.
fn own(sent: &Value) -> Value {
    let mut own = Map::new();
    for section in ["persistent", "transient"] {
        let mut flat = Map::new();
        if let Some(settings) = sent.get(section) {
            flatten("", settings, &mut flat);
        }
        let starts = |name: &str, with: &[&str]| with.iter().any(|start| name.starts_with(start));
        flat.retain(|name, _| starts(name, TAKEN) && !starts(name, LEFT));
        own.insert(section.to_owned(), flat.into());
    }
    json!(own)
}

/// Refuses a statement while `setting` is `false`.
pub(crate) fn check(node: &Node, setting: &str) -> Result<(), SqlError> {
    if node.settings.is_on(setting) {
        return Ok(());
    }
    let (kind, reason) = if setting == SQL_ENABLED {
        ("SQLFeatureDisabledException", "Invalid SQL query")
    } else {
        ("IllegalAccessException", "Invalid Query")
    };
    Err(SqlError {
        status: 400,
        kind: kind.to_owned(),
        reason: reason.to_owned(),
        details: format!(
            "Either {setting} or rest.action.multi.allow_explicit_index setting is false"
        ),
    })
}

#[cfg(test)]
mod tests;
