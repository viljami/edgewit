//! Requests that come through a proxy (ADR 0311): the client it asks for, and what it says about the user.

use std::net::SocketAddr;

use axum::{
    Json,
    extract::Request,
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use edgewit_security::authc::{Authc, Proxy};
use serde_json::json;

/// The client whose request `peer` sent with `headers`, and whether `peer` is a known proxy that names it. The client has
/// the port of the proxy, as in OpenSearch.
///
/// # Errors
///
/// OpenSearch's answer to a proxy that names no address.
pub fn client(
    authc: &Authc,
    peer: Option<SocketAddr>,
    headers: &HeaderMap,
) -> Result<(Option<SocketAddr>, bool), Box<Response>> {
    let (Some(xff), Some(proxy)) = (&authc.xff, peer) else {
        return Ok((peer, false));
    };
    let forwarded: Vec<_> = headers
        .get_all(&xff.header)
        .iter()
        .map(|value| String::from_utf8_lossy(value.as_bytes()))
        .collect();
    match xff.client(proxy.ip(), forwarded.iter().map(AsRef::as_ref)) {
        Ok(Some(client)) => Ok((Some(SocketAddr::new(client, proxy.port())), true)),
        Ok(None) => Ok((peer, false)),
        Err(reason) => {
            let body = json!({"error": {"status": "error", "reason": reason}});
            let answer = (StatusCode::INTERNAL_SERVER_ERROR, Json(body));
            Err(Box::new(answer.into_response()))
        }
    }
}

/// Takes the headers that `proxy` reads out of `request`: their names in lower case, and their values.
pub fn take(proxy: &Proxy, request: &mut Request) -> Vec<(String, String)> {
    let headers = request.headers_mut();
    let read = |name: &&_| proxy.reads(AsRef::<str>::as_ref(*name));
    let names: Vec<_> = headers.keys().filter(read).cloned().collect();
    let text = |value: &HeaderValue| String::from_utf8_lossy(value.as_bytes()).into_owned();
    let mut taken = Vec::new();
    for name in names {
        for value in headers.get_all(&name) {
            taken.push((name.as_str().to_owned(), text(value)));
        }
        headers.remove(&name);
    }
    taken
}
