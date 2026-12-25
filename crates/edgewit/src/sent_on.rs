//! Requests that Edgewit sends itself for one of a client, as whoever sent that one.

use axum::{
    body::{Body, Bytes},
    extract::{Query, Request},
    http::{Uri, header, request::Parts},
    response::Response,
};

use crate::{filter_path, params};

/// The request of `parts` with another `uri` and `body`.
pub fn request(mut parts: Parts, uri: &str, body: Bytes) -> Request {
    parts.uri = uri.parse().unwrap_or_default();
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.remove(header::TRANSFER_ENCODING);
    Request::from_parts(parts, Body::from(body))
}

/// The URL parameters of `uri`.
pub fn query(uri: &Uri) -> Vec<(String, String)> {
    Query::try_from_uri(uri).map_or_else(|_| Vec::new(), |Query(query)| query)
}

pub fn is_pretty(query: &[(String, String)]) -> bool {
    let asked = params::boolean(query, "pretty").ok().flatten();
    asked.unwrap_or(false)
}

/// `answer` with only what the `filter_path` of `query` leaves.
pub async fn filtered(answer: Response, query: &[(String, String)]) -> Response {
    match params::last(query, "filter_path") {
        Some(paths) => filter_path::filtered(answer, paths, is_pretty(query)).await,
        None => answer,
    }
}
