//! A fake Azure Blob service for the tests, addressed as Azurite is (`/<account>/<container>/<blob>`): blobs in
//! memory, every request's Shared Key signature checked as the service does, and listings in pages of three.

use std::{
    collections::BTreeMap,
    fmt::Write as _,
    sync::{Arc, Mutex},
};

use axum::{
    Router,
    extract::{Request, State},
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
};
use edgewit_objectstore::azure::{Credentials, sign};

/// The blobs, by `container/blob`.
type Blobs = Arc<Mutex<BTreeMap<String, Vec<u8>>>>;

pub const ACCOUNT: &str = "testaccount";

/// A running fake: its endpoint and what it holds.
pub struct FakeAzure {
    pub endpoint: String,
    pub blobs: Blobs,
}

/// The credentials the fake accepts: `test-key`, base64. Obviously fake.
pub fn credentials() -> Credentials {
    Credentials {
        account: ACCOUNT.to_owned(),
        key: "dGVzdC1rZXk=".to_owned(),
    }
}

/// Starts a fake on a free local port.
pub async fn start() -> FakeAzure {
    let blobs = Blobs::default();
    let app = Router::new()
        .fallback(handle)
        .with_state(Arc::clone(&blobs));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/{ACCOUNT}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    FakeAzure { endpoint, blobs }
}

async fn handle(State(blobs): State<Blobs>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    let query = pairs(parts.uri.query().unwrap_or_default());
    let mut headers: Vec<(String, String)> = parts
        .headers
        .iter()
        .map(|(name, value)| (name.as_str().to_owned(), value.to_str().unwrap().to_owned()))
        .collect();
    if parts.method != Method::PUT {
        headers.retain(|(name, _)| name != "content-length");
    }
    let expected = sign::authorization(
        &credentials(),
        &sign::Signed {
            method: parts.method.as_str(),
            path: parts.uri.path(),
            query: &query,
            headers: &headers,
        },
    )
    .unwrap();
    if parts
        .headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        != Some(expected.as_str())
    {
        return (StatusCode::FORBIDDEN, "AuthenticationFailed").into_response();
    }
    let path = decode(parts.uri.path());
    let Some(path) = path.strip_prefix(&format!("/{ACCOUNT}/")) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let param = |name: &str| {
        query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    };
    let mut blobs = blobs.lock().unwrap();
    match (parts.method, param("comp").as_deref()) {
        (Method::GET, Some("list")) => list(&blobs, path, &param),
        (Method::PUT, Some("metadata")) => {
            if blobs.contains_key(path) {
                StatusCode::OK.into_response()
            } else {
                StatusCode::NOT_FOUND.into_response()
            }
        }
        (Method::GET, None) => blobs
            .get(path)
            .map_or(StatusCode::NOT_FOUND.into_response(), |bytes| {
                bytes.clone().into_response()
            }),
        (Method::HEAD, None) => blobs
            .get(path)
            .map_or(StatusCode::NOT_FOUND.into_response(), |bytes| {
                ([("content-length", bytes.len().to_string())], ()).into_response()
            }),
        (Method::PUT, None) => {
            blobs.insert(path.to_owned(), body.to_vec());
            StatusCode::CREATED.into_response()
        }
        (Method::DELETE, None) => {
            if blobs.remove(path).is_some() {
                StatusCode::ACCEPTED.into_response()
            } else {
                StatusCode::NOT_FOUND.into_response()
            }
        }
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

/// List Blobs of `container`, three blobs or prefixes a page.
fn list(
    blobs: &BTreeMap<String, Vec<u8>>,
    container: &str,
    param: &dyn Fn(&str) -> Option<String>,
) -> Response {
    let prefix = param("prefix").unwrap_or_default();
    let delimited = param("delimiter").is_some();
    let after = param("marker").unwrap_or_default();
    let mut entries: Vec<(String, bool, usize)> = Vec::new();
    for (path, bytes) in blobs {
        let Some(name) = path.strip_prefix(&format!("{container}/")) else {
            continue;
        };
        let Some(rest) = name.strip_prefix(prefix.as_str()) else {
            continue;
        };
        let entry = match rest.split_once('/') {
            Some((dir, _)) if delimited => (format!("{prefix}{dir}/"), true, 0),
            _ => (name.to_owned(), false, bytes.len()),
        };
        if entry.0 > after && entries.last() != Some(&entry) {
            entries.push(entry);
        }
    }
    let page: Vec<_> = entries.iter().take(3).collect();
    let mut xml = String::from("<EnumerationResults><Blobs>");
    for (name, is_prefix, size) in &page {
        if *is_prefix {
            let _ = write!(xml, "<BlobPrefix><Name>{name}</Name></BlobPrefix>");
        } else {
            let _ = write!(
                xml,
                "<Blob><Name>{name}</Name><Properties><Last-Modified>Sat, 01 Jan 2000 00:00:00 GMT</Last-Modified>\
                 <Content-Length>{size}</Content-Length></Properties></Blob>"
            );
        }
    }
    xml.push_str("</Blobs>");
    if entries.len() > page.len() {
        let _ = write!(xml, "<NextMarker>{}</NextMarker>", page[2].0);
    } else {
        xml.push_str("<NextMarker />");
    }
    xml.push_str("</EnumerationResults>");
    xml.into_response()
}

fn pairs(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decode(name), decode(value))
        })
        .collect()
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' && at + 2 < bytes.len() {
            out.push(u8::from_str_radix(&text[at + 1..at + 3], 16).unwrap());
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    String::from_utf8(out).unwrap()
}
