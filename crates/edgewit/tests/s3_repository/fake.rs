//! A fake S3 for the tests: path-style buckets in memory, which check every request's `SigV4` signature as S3 does, and
//! answer `GET`, `PUT` (and copies), `HEAD`, `DELETE` and `ListObjectsV2` in pages of three.

use std::{
    collections::BTreeMap,
    fmt::Write as _,
    sync::{Arc, Mutex},
};

use axum::{
    Router,
    body::Bytes,
    extract::{Request, State},
    http::{HeaderMap, Method, StatusCode},
    response::{IntoResponse, Response},
};
use edgewit_objectstore::s3::{Credentials, sign};

/// The objects, by `bucket/key`.
type Objects = Arc<Mutex<BTreeMap<String, Vec<u8>>>>;

/// A running fake: its address and what it holds.
pub struct FakeS3 {
    pub endpoint: String,
    pub objects: Objects,
}

/// The credentials the fake accepts. Obviously fake.
pub fn credentials() -> Credentials {
    Credentials {
        access_key: "test-access".to_owned(),
        secret_key: "changeme".to_owned(),
        session_token: None,
    }
}

/// Starts a fake S3 on a free local port.
pub async fn start() -> FakeS3 {
    let objects = Objects::default();
    let app = Router::new()
        .fallback(handle)
        .with_state(Arc::clone(&objects));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    FakeS3 { endpoint, objects }
}

async fn handle(State(objects): State<Objects>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    let query: Vec<(String, String)> = parts.uri.query().map(url_pairs).unwrap_or_default();
    if let Err(why) = check_signature(
        &parts.method,
        parts.uri.path(),
        &query,
        &parts.headers,
        &body,
    ) {
        return (StatusCode::FORBIDDEN, why).into_response();
    }
    let path = decode(parts.uri.path().trim_start_matches('/'));
    let mut objects = objects.lock().unwrap();
    let (bucket, key) = path.split_once('/').unwrap_or((path.as_str(), ""));
    if key.is_empty() && parts.method == Method::GET {
        return list(&objects, bucket, &query);
    }
    match parts.method {
        Method::GET => objects
            .get(&path)
            .map_or(StatusCode::NOT_FOUND.into_response(), |bytes| {
                bytes.clone().into_response()
            }),
        Method::HEAD => objects
            .get(&path)
            .map_or(StatusCode::NOT_FOUND.into_response(), |bytes| {
                ([("content-length", bytes.len().to_string())], ()).into_response()
            }),
        Method::PUT => {
            let bytes = match parts.headers.get("x-amz-copy-source") {
                Some(source) => {
                    let source = decode(source.to_str().unwrap().trim_start_matches('/'));
                    match objects.get(&source) {
                        Some(bytes) => bytes.clone(),
                        None => return StatusCode::NOT_FOUND.into_response(),
                    }
                }
                None => body.to_vec(),
            };
            objects.insert(path, bytes);
            StatusCode::OK.into_response()
        }
        Method::DELETE => {
            objects.remove(&path);
            StatusCode::NO_CONTENT.into_response()
        }
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

/// `ListObjectsV2` of `bucket`, three keys or prefixes a page.
fn list(objects: &BTreeMap<String, Vec<u8>>, bucket: &str, query: &[(String, String)]) -> Response {
    let param = |name: &str| {
        query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    };
    let prefix = param("prefix").unwrap_or_default();
    let delimited = param("delimiter").is_some();
    let after = param("continuation-token").unwrap_or_default();
    let mut entries: Vec<(String, bool, usize)> = Vec::new();
    for (path, bytes) in objects.range(format!("{bucket}/")..) {
        let Some(key) = path.strip_prefix(&format!("{bucket}/")) else {
            break;
        };
        let Some(rest) = key.strip_prefix(prefix.as_str()) else {
            continue;
        };
        let entry = match rest.split_once('/') {
            Some((dir, _)) if delimited => (format!("{prefix}{dir}/"), true, 0),
            _ => (key.to_owned(), false, bytes.len()),
        };
        if entry.0 > after && entries.last() != Some(&entry) {
            entries.push(entry);
        }
    }
    let page: Vec<_> = entries.iter().take(3).collect();
    let truncated = entries.len() > page.len();
    let mut xml = format!("<ListBucketResult><IsTruncated>{truncated}</IsTruncated>");
    if truncated {
        let _ = write!(
            xml,
            "<NextContinuationToken>{}</NextContinuationToken>",
            page[2].0
        );
    }
    for (key, is_prefix, size) in page {
        if *is_prefix {
            let _ = write!(
                xml,
                "<CommonPrefixes><Prefix>{key}</Prefix></CommonPrefixes>"
            );
        } else {
            let _ = write!(
                xml,
                "<Contents><Key>{key}</Key><LastModified>2000-01-01T00:00:00.000Z</LastModified><Size>{size}</Size></Contents>"
            );
        }
    }
    xml.push_str("</ListBucketResult>");
    xml.into_response()
}

/// Checks a request's signature and body hash as S3 does.
fn check_signature(
    method: &Method,
    path: &str,
    query: &[(String, String)],
    headers: &HeaderMap,
    body: &Bytes,
) -> Result<(), String> {
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
            .ok_or_else(|| format!("no {name}"))
    };
    let authorization = header("authorization")?;
    let payload_hash = header("x-amz-content-sha256")?;
    if payload_hash != sign::sha256_hex(body) {
        return Err("the body does not match x-amz-content-sha256".to_owned());
    }
    let signed_names = authorization
        .split("SignedHeaders=")
        .nth(1)
        .and_then(|rest| rest.split(',').next())
        .ok_or("no SignedHeaders")?;
    let signed: Vec<(String, String)> = signed_names
        .split(';')
        .map(|name| header(name).map(|value| (name.to_owned(), value)))
        .collect::<Result<_, _>>()?;
    let expected = sign::authorization(
        &credentials(),
        &sign::Signed {
            method: method.as_str(),
            path,
            query,
            headers: &signed,
            payload_hash: &payload_hash,
            amz_date: &header("x-amz-date")?,
            region: "us-east-1",
        },
    );
    if expected == authorization {
        Ok(())
    } else {
        Err(format!("SignatureDoesNotMatch: {authorization}"))
    }
}

/// A query's pairs, decoded.
fn url_pairs(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decode(name), decode(value))
        })
        .collect()
}

/// Percent-decoding.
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
