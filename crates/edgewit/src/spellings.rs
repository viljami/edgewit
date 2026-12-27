//! OpenSearch's other names for a request, before anything reads its path (ADR 0237): `_mappings` is `_mapping`, a `POST` to
//! an index's `_mapping` is a `PUT`, `/_settings` is `/_all/_settings`, and `hotthreads` is `hot_threads`.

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

#[cfg(test)]
mod tests;
