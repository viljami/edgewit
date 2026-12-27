//! `GET /_plugins/_security/api/certificates[/{node_id}]`: the certificates of each node (ADR 0399). The security layer
//! lets only administrators through; without it, there is no such endpoint.

use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::{Method, Uri},
    response::{IntoResponse, Response},
};
use edgewit_security::certificate::Details;
use serde_json::{Map, Value, json};

use crate::{
    error::{self, OpenSearchError},
    node::Node,
    params, render,
    tls::renew::Identity,
};

/// The kinds of certificates by the names that `cert_type` has for them. A node shows the same certificate to the nodes it
/// calls as to those that call it.
const KINDS: [&str; 3] = ["http", "transport", "transport_client"];

/// Handles `GET /_plugins/_security/api/certificates`.
///
/// # Errors
///
/// A 400 for an unrecognized parameter or another `cert_type`.
#[utoipa::path(
    get,
    path = "/_plugins/_security/api/certificates",
    responses((status = 200, description = "The certificates of every node."))
)]
pub async fn all(
    State(node): State<Arc<Node>>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(&node, "_all", &uri, &query)
}

/// Handles `GET /_plugins/_security/api/certificates/{node_id}`.
///
/// # Errors
///
/// As [`all`].
#[utoipa::path(
    get,
    path = "/_plugins/_security/api/certificates/{node_id}",
    params(("node_id" = String, Path, description = "Node ids, names or patterns.")),
    responses((status = 200, description = "The certificates of the matching nodes."))
)]
pub async fn of_nodes(
    State(node): State<Arc<Node>>,
    Path(nodes): Path<String>,
    uri: Uri,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Response, Response> {
    answer(&node, &nodes, &uri, &query)
}

fn answer(
    node: &Node,
    nodes: &str,
    uri: &Uri,
    query: &[(String, String)],
) -> Result<Response, Response> {
    let Some(certificates) = &node.certificates else {
        return Err(error::no_handler_sync(&Method::GET, uri).into_response());
    };
    params::check(uri, query, &["cert_type", "timeout"])?;
    super::timeout(query, "CertificatesInfoNodesRequest")?;
    let pretty = render::is_pretty(query)?;
    let wanted = params::last(query, "cert_type").filter(|kind| !matches!(*kind, "" | "all"));
    if let Some(kind) = wanted.filter(|kind| !KINDS.contains(kind)) {
        let known = KINDS.join(", ");
        return Err(OpenSearchError::illegal_argument(format!(
            "wrong certificate type {kind}. Please use one of [{known}]"
        ))
        .into_response());
    }
    let mut shown = Map::new();
    for kind in KINDS {
        if wanted.is_none_or(|wanted| wanted == kind) {
            let identity = match kind {
                "http" => certificates.http.get(),
                _ => certificates.transport.get(),
            };
            let list = identity.map_or_else(Vec::new, |identity| listed(identity));
            shown.insert(kind.to_owned(), list.into());
        }
    }
    let entry = json!({"name": node.name, "certificates": shown});
    let body = super::of_this_node(node, nodes, entry);
    Ok(render::json(&body, pretty))
}

/// The authorities first, whose keys a node does not have, and then its own certificates.
fn listed(identity: &Identity) -> Vec<Value> {
    let authorities = identity.authorities().iter();
    let own = identity.details();
    let authorities = authorities.map(|one| described(one, false));
    authorities
        .chain(own.iter().map(|one| described(one, true)))
        .collect()
}

fn described(details: &Details, has_private_key: bool) -> Value {
    let mut entry = json!(details);
    entry["format"] = "pem".into();
    entry["alias"] = Value::Null;
    entry["has_private_key"] = has_private_key.into();
    entry
}

#[cfg(test)]
mod tests;
