//! A fake Cloud Storage for the tests: a token URI that checks each service account JWT against the account's public
//! key, and the JSON API's object calls, in memory, for requests with a token it issued; listings in pages of three.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, OnceLock},
};

use axum::{
    Router,
    extract::{Request, State},
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
};
use base64::Engine as _;
use rsa::{
    Generate, PrivateKey,
    pkcs1v15::{Signature, VerifyingKey},
    pkcs8::{EncodePrivateKey, LineEnding},
    sha2::Sha256,
    signature::Verifier,
};
use serde_json::{Value, json};

/// What the fake holds: objects by `bucket/name`, and the tokens it issued.
#[derive(Default)]
pub struct Service {
    pub objects: BTreeMap<String, Vec<u8>>,
    pub tokens: Vec<String>,
}

type Shared = Arc<Mutex<Service>>;

/// A running fake: its endpoint, the service account key file that gets its tokens, and what it holds.
pub struct FakeGcs {
    pub endpoint: String,
    pub key_file: String,
    pub service: Shared,
}

/// The service account's key, made once per test run: no key is kept in the repository.
fn key() -> &'static PrivateKey {
    static KEY: OnceLock<PrivateKey> = OnceLock::new();
    KEY.get_or_init(PrivateKey::generate)
}

/// Starts a fake on a free local port.
pub async fn start() -> FakeGcs {
    let service = Shared::default();
    let app = Router::new()
        .fallback(handle)
        .with_state(Arc::clone(&service));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let key_file = json!({
        "type": "service_account",
        "client_email": "edgewit@test.invalid",
        "private_key": *key().to_pkcs8_pem(LineEnding::LF).unwrap(),
        "token_uri": format!("{endpoint}/token"),
    })
    .to_string();
    FakeGcs {
        endpoint,
        key_file,
        service,
    }
}

async fn handle(State(service): State<Shared>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let body = axum::body::to_bytes(body, usize::MAX).await.unwrap();
    let query = crate::url::pairs(parts.uri.query().unwrap_or_default());
    let param = |name: &str| {
        query
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    };
    let mut service = service.lock().unwrap();
    if parts.uri.path() == "/token" {
        return token(&mut service, &String::from_utf8_lossy(&body));
    }
    let bearer = parts
        .headers
        .get("authorization")
        .and_then(|value| value.to_str().ok()?.strip_prefix("Bearer "));
    if !bearer.is_some_and(|token| service.tokens.iter().any(|issued| issued == token)) {
        return (StatusCode::UNAUTHORIZED, "no valid token").into_response();
    }
    let path = parts.uri.path().to_owned();
    if let Some(bucket) = path
        .strip_prefix("/upload/storage/v1/b/")
        .and_then(|rest| rest.strip_suffix("/o"))
    {
        let name = format!("{}/{}", crate::url::decode(bucket), param("name").unwrap());
        service.objects.insert(name, body.to_vec());
        return StatusCode::OK.into_response();
    }
    let Some((bucket, object)) = path
        .strip_prefix("/storage/v1/b/")
        .and_then(|rest| rest.split_once("/o"))
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let bucket = crate::url::decode(bucket);
    let Some(object) = object.strip_prefix('/') else {
        return list(&service.objects, &bucket, &param);
    };
    let name = format!("{bucket}/{}", crate::url::decode(object));
    let Some(bytes) = service.objects.get(&name).cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match parts.method {
        Method::GET if param("alt").as_deref() == Some("media") => bytes.into_response(),
        Method::GET | Method::PATCH => axum::Json(resource(&name, &bytes)).into_response(),
        Method::DELETE => {
            service.objects.remove(&name);
            StatusCode::NO_CONTENT.into_response()
        }
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

/// The token URI: an access token for a JWT bearer assertion the service account's key signed.
fn token(service: &mut Service, form: &str) -> Response {
    let form = crate::url::pairs(form);
    let field = |name: &str| {
        form.iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };
    if field("grant_type") != Some("urn:ietf:params:oauth:grant-type:jwt-bearer") {
        return (StatusCode::BAD_REQUEST, "unsupported_grant_type").into_response();
    }
    let assertion = field("assertion").unwrap_or_default();
    let Some((signed, signature)) = assertion.rsplit_once('.') else {
        return (StatusCode::BAD_REQUEST, "invalid_grant").into_response();
    };
    let url = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let signature = Signature::try_from(url.decode(signature).unwrap().as_slice()).unwrap();
    if VerifyingKey::<Sha256>::new(key().to_public_key())
        .verify(signed.as_bytes(), &signature)
        .is_err()
    {
        return (StatusCode::BAD_REQUEST, "invalid_grant: bad signature").into_response();
    }
    let claims: Value =
        serde_json::from_slice(&url.decode(signed.split('.').nth(1).unwrap()).unwrap()).unwrap();
    assert_eq!(claims["iss"], "edgewit@test.invalid");
    assert_eq!(
        claims["scope"],
        "https://www.googleapis.com/auth/devstorage.read_write"
    );
    assert!(
        claims["aud"].as_str().unwrap().ends_with("/token"),
        "{claims}"
    );
    assert_eq!(
        claims["exp"].as_i64().unwrap() - claims["iat"].as_i64().unwrap(),
        3600
    );
    let issued = format!("test-token-{}", service.tokens.len() + 1);
    service.tokens.push(issued.clone());
    axum::Json(json!({"access_token": issued, "expires_in": 3599, "token_type": "Bearer"}))
        .into_response()
}

/// An object resource: its name, size (a string, as the JSON API sends it) and update time.
fn resource(name: &str, bytes: &[u8]) -> Value {
    let (_, object) = name.split_once('/').unwrap();
    json!({"name": object, "size": bytes.len().to_string(), "updated": "2000-01-01T00:00:00.000Z"})
}

/// Objects: list of `bucket`, three objects or prefixes a page.
fn list(
    objects: &BTreeMap<String, Vec<u8>>,
    bucket: &str,
    param: &dyn Fn(&str) -> Option<String>,
) -> Response {
    let prefix = param("prefix").unwrap_or_default();
    let delimited = param("delimiter").is_some();
    let after = param("pageToken").unwrap_or_default();
    let mut entries: Vec<(String, Option<Value>)> = Vec::new();
    for (path, bytes) in objects {
        let Some(name) = path.strip_prefix(&format!("{bucket}/")) else {
            continue;
        };
        let Some(rest) = name.strip_prefix(prefix.as_str()) else {
            continue;
        };
        let entry = match rest.split_once('/') {
            Some((dir, _)) if delimited => (format!("{prefix}{dir}/"), None),
            _ => (name.to_owned(), Some(resource(path, bytes))),
        };
        if entry.0 > after && entries.last().map(|last| &last.0) != Some(&entry.0) {
            entries.push(entry);
        }
    }
    let page = &entries[..entries.len().min(3)];
    let mut answer = json!({
        "kind": "storage#objects",
        "items": page.iter().filter_map(|(_, item)| item.clone()).collect::<Vec<_>>(),
        "prefixes": page.iter().filter(|(_, item)| item.is_none()).map(|(name, _)| name).collect::<Vec<_>>(),
    });
    if entries.len() > page.len() {
        answer["nextPageToken"] = json!(page[2].0);
    }
    axum::Json(answer).into_response()
}
