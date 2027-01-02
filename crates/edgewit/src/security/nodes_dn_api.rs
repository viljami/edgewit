//! `/_plugins/_security/api/nodesdn` (ADR 0474): which nodes may join, where `security.nodes_dn_dynamic_config_enabled` lets
//! the REST API say so.

use axum::{
    extract::Request,
    http::Method,
    response::{IntoResponse, Response},
};
use edgewit_security::{
    Subject,
    nodes_dn::NodesDn,
    rest::{self, Reply, nodes_dn::Changed},
};
use serde_json::{Value, json};

use super::{
    Layer,
    access::refuse_own,
    api::{json_body, reply},
    audit::compliance::internal_config_written,
    store::NODES_DN_FILE,
};
use crate::{error, params};

/// The permission to see and change them: `restapi:admin/nodesdn`.
const PERMISSION: &str = "nodesdn";

/// Answers `/api/nodesdn`, or `/api/nodesdn/{name}`.
pub(super) async fn handle(
    layer: &Layer,
    subject: &Subject,
    name: Option<&str>,
    request: Request,
) -> Response {
    let method = request.method().clone();
    if !layer.nodes.is_changeable {
        return error::no_handler_sync(&method, request.uri()).into_response();
    }
    let allowed: &[Method] = match name {
        Some(_) => &[Method::PUT, Method::GET, Method::DELETE, Method::PATCH],
        None => &[Method::GET, Method::PATCH],
    };
    if !allowed.contains(&method) {
        return error::method_not_allowed(allowed, &method, request.uri());
    }
    if let Some(refused) = refuse_own(layer, subject, (PERMISSION, &method)) {
        return refused;
    }
    if method == Method::GET {
        return shown(layer, name, &request);
    }
    let body = match json_body(request).await {
        Ok(body) => body,
        Err(refused) => return refused,
    };
    change(layer, |current| match (&method, name) {
        (&Method::PUT, Some(name)) => rest::nodes_dn::put(current, name, &body),
        (&Method::DELETE, Some(name)) => rest::nodes_dn::delete(current, name),
        _ => rest::nodes_dn::patch(current, name, &body),
    })
    .await
}

/// The entries; with `show_all`, those of the configuration too.
fn shown(layer: &Layer, name: Option<&str>, request: &Request) -> Response {
    let query = params::pairs(request.uri());
    let show_all = params::check(request.uri(), &query, &["show_all"])
        .and_then(|()| params::boolean(&query, "show_all"));
    match show_all {
        Ok(show_all) => {
            let fixed = show_all
                .unwrap_or(false)
                .then_some(layer.nodes.fixed.as_slice());
            reply(&rest::nodes_dn::get(&layer.nodes.entries(), name, fixed))
        }
        Err(refused) => refused.into_response(),
    }
}

/// Applies `operation` to the entries, then saves the result and answers the nodes it names. Changes run one at a time,
/// with the other changes of the security configuration.
async fn change(layer: &Layer, operation: impl FnOnce(&NodesDn) -> Changed) -> Response {
    if !layer.store.is_writable() {
        return reply(&Reply::forbidden(
            "security.source is \"files\": change nodes_dn.yml in security.config_dir and restart",
        ));
    }
    let _one_at_a_time = layer.writes.lock().await;
    let current = layer.nodes.entries();
    let (next, answer) = match operation(&current) {
        Ok(changed) => changed,
        Err(refused) => return reply(&refused),
    };
    if let Err(failed) = layer.save(NODES_DN_FILE, &next).await {
        return failed;
    }
    let document = |entries: &NodesDn| -> Value { json!({"nodesdn": entries}) };
    internal_config_written(&document(&current), &document(&next));
    layer.nodes.replace(next);
    reply(&answer)
}

#[cfg(test)]
mod tests;
