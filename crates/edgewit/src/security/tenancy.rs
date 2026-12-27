//! Saved objects per Dashboards tenant (ADR 0091): a request to the Dashboards index with a `securitytenant` header
//! runs on the tenant's own index, as the security plugin's multitenancy handler sends it there
//! ([`edgewit_security::tenancy`]). The request's path and, for `_bulk` and `_mget`, its items are rewritten; a write
//! to a tenant index that does not exist yet creates it as the plugin does, as `<alias>_1` with the alias.

use axum::{
    body::{Body as HttpBody, to_bytes},
    extract::Request,
    response::{IntoResponse, Response},
};
use edgewit_security::{
    Subject,
    action::{Body, Required},
    tenancy::{self, Decision},
    tenants,
};
use serde_json::{Value, json};

use super::{Layer, audit, forbidden};
use crate::error::OpenSearchError;

/// What the tenant rules make of a request.
pub enum Routed {
    /// Not a tenant's request: the usual permission checks decide.
    Checked(Request),
    /// Allowed by the tenant permission, possibly rewritten to the tenant's index.
    Allowed(Request),
    /// Refused, or failed while preparing.
    Refused(Response),
}

/// Applies the tenant rules to `request` of `subject`, which needs `required`; `action` is its main action.
pub async fn route(
    layer: &Layer,
    subject: &Subject,
    (required, action): (&Required, &str),
    request: Request,
) -> Routed {
    let dashboards = &layer.dashboards.get();
    if !dashboards.multitenancy_enabled || subject.user.name == dashboards.server_username {
        return Routed::Checked(request);
    }
    let mut names: Vec<String> = required
        .indices
        .iter()
        .flat_map(|(_, expression)| expression.split(','))
        .map(str::to_owned)
        .collect();
    let items = matches!(required.body, Some(Body::Bulk { .. } | Body::Mget { .. }));
    let (parts, body) = request.into_parts();
    let body = if items {
        let Ok(bytes) = to_bytes(body, usize::MAX).await else {
            return Routed::Refused(OpenSearchError::too_large().into_response());
        };
        names.extend(item_indices(required.body.as_ref(), &bytes));
        HttpBody::from(bytes)
    } else {
        body
    };
    names.sort();
    names.dedup();
    let request = Request::from_parts(parts, body);
    // As the plugin, only a request on one index or alias by name: patterns and lists take the usual checks.
    let [name] = names.as_slice() else {
        return Routed::Checked(request);
    };
    if name.contains(['*', '?']) {
        return Routed::Checked(request);
    }
    let tenant = tenants::requested(|header| {
        request
            .headers()
            .get(header)
            .and_then(|value| value.to_str().ok())
    })
    .map(str::to_owned);
    let catalog = layer.engine.catalog();
    let config = layer.security.config();
    let decision = tenancy::decide(
        (&config, dashboards),
        subject,
        tenant.as_deref(),
        (action, name),
        |index| {
            catalog.get(index).and_then(|meta| {
                meta.aliases
                    .into_keys()
                    .find(|alias| alias.starts_with(&dashboards.index))
            })
        },
    );
    match decision {
        Decision::Continue => Routed::Checked(request),
        Decision::Allow => Routed::Allowed(request),
        Decision::Deny(reason) => {
            audit::missing_privileges(action, name);
            tracing::debug!("Dashboards multitenancy: {reason}");
            Routed::Refused(forbidden([action], &subject.user).into_response())
        }
        Decision::Replace(alias) => match replace(layer, request, name, &alias, action).await {
            Ok(request) => Routed::Allowed(request),
            Err(err) => Routed::Refused(err.into_response()),
        },
    }
}

/// `request` on `alias` instead of `name`, creating the tenant's index first for a write when it is missing.
async fn replace(
    layer: &Layer,
    request: Request,
    name: &str,
    alias: &str,
    action: &str,
) -> Result<Request, OpenSearchError> {
    let (mut parts, body) = request.into_parts();
    let path = parts.uri.path();
    let rest = path.strip_prefix('/').unwrap_or(path);
    let (first, tail) = rest
        .split_once('/')
        .map_or((rest, ""), |(first, tail)| (first, tail));
    if first == name {
        let query = parts
            .uri
            .query()
            .map(|query| format!("?{query}"))
            .unwrap_or_default();
        let slash = if tail.is_empty() && !path.ends_with('/') {
            ""
        } else {
            "/"
        };
        parts.uri = format!("/{alias}{slash}{tail}{query}")
            .parse()
            .map_err(|_| {
                OpenSearchError::illegal_argument("the tenant index cannot be named in the path")
            })?;
    }
    let bytes = to_bytes(body, usize::MAX)
        .await
        .map_err(|_| OpenSearchError::too_large())?;
    let bytes = rewrite_items(parts.uri.path(), &bytes, name, alias);
    let reads = action.starts_with("indices:data/read/") || action == "indices:admin/get";
    if !reads && !exists(layer, alias) {
        create(layer, alias).await?;
    }
    Ok(Request::from_parts(parts, HttpBody::from(bytes)))
}

/// Whether `alias` names an index or an alias.
fn exists(layer: &Layer, alias: &str) -> bool {
    layer
        .engine
        .catalog()
        .resolve(alias)
        .is_ok_and(|found| !found.is_empty())
}

/// Creates `<alias>_1` with the alias, as the plugin creates a tenant's index: one shard, replicas `0-1`.
async fn create(layer: &Layer, alias: &str) -> Result<(), OpenSearchError> {
    let engine = std::sync::Arc::clone(&layer.engine);
    let (name, body) = (
        format!("{alias}_1"),
        json!({
            "settings": {"number_of_shards": 1, "auto_expand_replicas": "0-1"},
            "aliases": {alias: {}},
        }),
    );
    tokio::task::spawn_blocking(move || crate::restore::create(&engine, &name, &body))
        .await
        .map_err(|_| OpenSearchError::illegal_argument("the tenant index could not be created"))?
        .map_err(OpenSearchError::from)
}

/// The indices the items of a `_bulk` or `_mget` body name.
fn item_indices(body: Option<&Body>, bytes: &[u8]) -> Vec<String> {
    let default = match body {
        Some(Body::Bulk { default_index } | Body::Mget { default_index }) => default_index.clone(),
        _ => None,
    };
    let mut out = Vec::new();
    let mut add = |index: Option<&str>| {
        if let Some(index) = index.map(str::to_owned).or_else(|| default.clone()) {
            out.push(index);
        }
    };
    match body {
        Some(Body::Bulk { .. }) => {
            for action in bulk_actions(bytes) {
                add(action.as_ref().and_then(|value| value["_index"].as_str()));
            }
        }
        Some(Body::Mget { .. }) => {
            let value: Value = serde_json::from_slice(bytes).unwrap_or_default();
            for doc in value["docs"].as_array().into_iter().flatten() {
                add(doc["_index"].as_str());
            }
            if value["ids"].is_array() {
                add(None);
            }
        }
        _ => {}
    }
    out
}

/// The action of each operation of a `_bulk` body (the object inside `{"index": {…}}`), `None` for one that does not
/// parse.
fn bulk_actions(bytes: &[u8]) -> Vec<Option<Value>> {
    let text = String::from_utf8_lossy(bytes);
    let mut out = Vec::new();
    let mut source_next = false;
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        if std::mem::take(&mut source_next) {
            continue;
        }
        let parsed: Option<(String, Value)> =
            serde_json::from_str::<Value>(line).ok().and_then(|value| {
                value
                    .as_object()?
                    .iter()
                    .next()
                    .map(|(op, inner)| (op.clone(), inner.clone()))
            });
        source_next = parsed.as_ref().is_some_and(|(op, _)| op != "delete");
        out.push(parsed.map(|(_, inner)| inner));
    }
    out
}

/// A `_bulk` or `_mget` body with the items that name `name` naming `alias`; any other body unchanged.
fn rewrite_items(path: &str, bytes: &[u8], name: &str, alias: &str) -> Vec<u8> {
    if path.ends_with("/_bulk") {
        let text = String::from_utf8_lossy(bytes);
        let mut source_next = false;
        let mut out = String::with_capacity(text.len());
        for line in text.split_inclusive('\n') {
            if line.trim().is_empty() || std::mem::take(&mut source_next) {
                out.push_str(line);
                continue;
            }
            let Ok(Value::Object(mut action)) = serde_json::from_str::<Value>(line) else {
                out.push_str(line);
                continue;
            };
            let Some((op, inner)) = action.iter_mut().next() else {
                out.push_str(line);
                continue;
            };
            source_next = op != "delete";
            if inner["_index"] == name {
                inner["_index"] = Value::String(alias.to_owned());
                out.push_str(&Value::Object(action).to_string());
                out.push_str(if line.ends_with('\n') { "\n" } else { "" });
            } else {
                out.push_str(line);
            }
        }
        return out.into_bytes();
    }
    if path.ends_with("/_mget")
        && let Ok(mut value) = serde_json::from_slice::<Value>(bytes)
    {
        let docs = value.get_mut("docs").and_then(Value::as_array_mut);
        for doc in docs.into_iter().flatten() {
            if doc["_index"] == name {
                doc["_index"] = Value::String(alias.to_owned());
            }
        }
        return value.to_string().into_bytes();
    }
    bytes.to_vec()
}

#[cfg(test)]
mod tests;
