//! `DELETE /_plugins/_security/api/cache` and `…/cache/user/{name}` (ADR 0364): every node forgets who signed in, so the
//! next request of each user asks the directory again for its password and roles. A single user is not worth keeping
//! the others for: they sign in again with their next request.

use axum::{http::Method, response::Response};
use edgewit_security::{Subject, rest::Reply};

use super::{Layer, access::refuse_api, api::reply, store::FORGOTTEN};
use crate::nodes_stats::system::now_millis;

pub async fn flush(layer: &Layer, subject: &Subject, name: Option<&str>) -> Response {
    if let Some(refused) = refuse_api(layer, subject, ("cache", &Method::DELETE)) {
        return refused;
    }
    // Every node of a cluster forgets when it gets the file (`Layer::reload`).
    let now = now_millis().to_string();
    let forgotten = layer.persist(FORGOTTEN, now.into_bytes(), |_| {
        layer.forget();
        Ok(())
    });
    if let Err(err) = forgotten.await {
        return reply(&Reply::internal(&format!(
            "Cannot flush cache due to {err}."
        )));
    }
    let message = match name {
        Some(name) => format!("Cache invalidated for user: {name}"),
        None => "Cache flushed successfully.".to_owned(),
    };
    reply(&Reply::message(200, &message))
}
