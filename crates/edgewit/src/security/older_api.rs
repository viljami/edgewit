//! `GET|POST|PUT /_plugins/_security/api/cache`, `POST …/api/migrate` and `GET …/api/validate` (ADR 0516): requests that
//! OpenSearch's specification still has and its security plugin answered until 2.19. Nothing is done for them: the cache
//! can only be emptied, and there is no configuration of `OpenDistro` 6 to migrate.

use axum::{
    extract::Request,
    response::{IntoResponse, Response},
};
use edgewit_security::{Subject, rest::Reply};

use super::{Layer, access::refuse_api, api::reply};
use crate::params;

/// Why there is nothing to migrate or to validate for it.
const MIGRATED: &str = "Can not migrate configuration because it was already migrated.";

/// Answers `/api/{endpoint}` with why it does nothing.
pub fn answer(layer: &Layer, subject: &Subject, endpoint: &str, request: &Request) -> Response {
    if let Some(refused) = refuse_api(layer, subject, (endpoint, request.method())) {
        return refused;
    }
    if endpoint == "cache" {
        let method = request.method();
        let refused = format!("Method {method} not supported for this action.");
        return reply(&Reply::message(501, &refused));
    }
    let query = params::pairs(request.uri());
    let known: &[&str] = if endpoint == "validate" {
        &["accept_invalid"]
    } else {
        &[]
    };
    let read = params::check(request.uri(), &query, known)
        .and_then(|()| params::boolean(&query, "accept_invalid"));
    match read {
        Ok(_) => reply(&Reply::bad_request(MIGRATED)),
        Err(refused) => refused.into_response(),
    }
}
