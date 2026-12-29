//! OpenSearch's other names for a request, before anything reads its path (ADR 0237): `_mappings` is `_mapping`, a `POST` to
//! an index's `_mapping` is a `PUT`, `/_settings` is `/_all/_settings`, and `hotthreads` is `hot_threads`. The indices of a
//! path can stand in the parameter `index` instead (ADR 0480): `/_search?index=logs` is `/logs/_search`.

use std::borrow::Cow;

use axum::{
    Router,
    extract::Request,
    http::{Method, Uri},
    middleware,
};

/// `router` behind this module.
pub fn layer(router: Router) -> Router {
    Router::new()
        .fallback_service(router)
        .layer(middleware::map_request(spell))
}

async fn spell(mut request: Request) -> Request {
    if let Some(uri) = placed(request.method(), request.uri()) {
        *request.uri_mut() = uri;
    }
    if let Some((method, uri)) = spelled(request.method(), request.uri()) {
        *request.method_mut() = method;
        *request.uri_mut() = uri;
    }
    request
}

/// The request that `method` and `uri` stand for; `None` for one that has no other name.
fn spelled(method: &Method, uri: &Uri) -> Option<(Method, Uri)> {
    let path = uri.path().trim_end_matches('/').strip_prefix('/')?;
    let segments: Vec<&str> = path.split('/').collect();
    let (method, path) = match segments.as_slice() {
        ["_mappings"] => (method, Cow::from("_mapping")),
        [index, "_mapping" | "_mappings"] => {
            let method = match *method {
                Method::POST => &Method::PUT,
                _ => method,
            };
            (method, format!("{index}/_mapping").into())
        }
        ["_settings"] if [Method::GET, Method::PUT].contains(method) => {
            (method, "_all/_settings".into())
        }
        ["_settings", names] if method == Method::GET => {
            (method, format!("_all/_settings/{names}").into())
        }
        ["_nodes", .., "hotthreads"] | ["_cluster", "nodes", .., "hotthreads"]
            if method == Method::GET =>
        {
            (
                method,
                format!("{}hot_threads", path.trim_end_matches("hotthreads")).into(),
            )
        }
        _ => return None,
    };
    let query = uri.query().map(|query| format!("?{query}"));
    let uri = format!("/{path}{}", query.unwrap_or_default());
    Some((method.clone(), uri.parse().ok()?))
}

/// `uri` with the indices of its parameter `index` (`indices` for the cluster state) in the path, where OpenSearch has a path for them; `None` without that
/// parameter, or for a path that has no indices. Those that the path has already count.
fn placed(method: &Method, uri: &Uri) -> Option<Uri> {
    let path = uri.path().trim_matches('/');
    let segments: Vec<&str> = path.split('/').collect();
    let name = match segments.as_slice() {
        ["_cluster", "state", ..] => "indices",
        _ => "index",
    };
    let (named, others): (Vec<&str>, Vec<&str>) = uri
        .query()?
        .split('&')
        .partition(|pair| pair.split('=').next() == Some(name));
    let named = named.last()?.split_once('=').map_or("", |(_, names)| names);
    // What a query has as it is means something else in a path.
    let named = named.replace('+', "%20").replace('/', "%2F");
    let path = match place(method, &segments)? {
        Place::Taken => path.to_owned(),
        _ if named.is_empty() => path.to_owned(),
        Place::Before => format!("{named}/{path}"),
        Place::After => format!("{path}/{named}"),
        Place::AfterAll => format!("{path}/_all/{named}"),
    };
    let mark = if others.is_empty() { "" } else { "?" };
    format!("/{path}{mark}{}", others.join("&")).parse().ok()
}

/// Where a path has its indices.
#[derive(Clone, Copy)]
enum Place {
    /// It has them.
    Taken,
    Before,
    After,
    /// After the parts of an answer that a path without them has all of.
    AfterAll,
}

fn place(method: &Method, segments: &[&str]) -> Option<Place> {
    match segments {
        // A mapping is changed only for the indices of a path.
        ["_mapping" | "_mappings", ..] if ![Method::GET, Method::HEAD].contains(method) => None,
        [
            "_alias" | "_analyze" | "_bulk" | "_close" | "_count" | "_field_caps" | "_flush"
            | "_forcemerge" | "_mapping" | "_mappings" | "_mget" | "_msearch" | "_mtermvectors"
            | "_open" | "_rank_eval" | "_recovery" | "_refresh" | "_search" | "_search_shards"
            | "_segments" | "_settings" | "_shard_stores" | "_stats",
        ]
        | ["_alias" | "_settings" | "_stats", _]
        | ["_cache", "clear"]
        | ["_mapping" | "_mappings", "field", _]
        | ["_msearch" | "_search", "template"]
        | ["_validate", "query"] => Some(Place::Before),
        [
            "_cat",
            "count" | "indices" | "recovery" | "segment_replication" | "segments" | "shards",
        ]
        | ["_cluster", "health"]
        | ["_cluster", "state", _]
        | ["_list", "indices" | "shards"] => Some(Place::After),
        ["_cluster", "state"] => Some(Place::AfterAll),
        [
            "_cat",
            "count" | "indices" | "recovery" | "segment_replication" | "segments" | "shards",
            _,
        ]
        | ["_cluster", "state", _, _]
        | ["_cluster", "health", _]
        | ["_list", "indices" | "shards", _] => Some(Place::Taken),
        [index, ..] if !index.is_empty() && (!index.starts_with('_') || *index == "_all") => {
            Some(Place::Taken)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
