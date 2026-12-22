//! API keys (ADR 0089): the tokens of `/_plugins/_security/api/apitokens`, kept in `<data_dir>/_security/
//! api_tokens.json` as their hashes, never the tokens. The rules are `edgewit_security::apitoken`'s.
//!
//! In a cluster a token would sign in only on the node that keeps it, so creating and revoking are refused there for
//! now; listing works.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{PoisonError, RwLock},
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    extract::Request,
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
};
use edgewit_security::{
    Subject,
    apitoken::{self, ApiToken, CreateRequest, Settings},
    rest::Reply,
};
use serde_json::{Value, json};

use super::{Layer, api, audit, store};
use crate::{error, render};

const FILE: &str = "api_tokens.json";

/// The API keys in force, and where they are kept.
#[derive(Debug)]
pub struct Tokens {
    settings: Settings,
    /// Where they are saved; `None` where they cannot be changed (in a cluster).
    dir: Option<PathBuf>,
    list: RwLock<Vec<ApiToken>>,
}

impl Tokens {
    /// The settings of API keys.
    #[must_use]
    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// No API keys: off.
    #[must_use]
    pub fn off() -> Self {
        Self {
            settings: Settings::default(),
            dir: None,
            list: RwLock::new(Vec::new()),
        }
    }

    /// The keys kept in `dir` (`<data_dir>/_security`), with `settings`; `writable` unless in a cluster.
    ///
    /// # Errors
    ///
    /// The file exists but cannot be read or parsed.
    pub fn load(dir: &Path, settings: Settings, writable: bool) -> Result<Self, String> {
        let path = dir.join(FILE);
        let list = match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|err| format!("cannot parse {}: {err}", path.display()))?,
            Err(err) if err.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(err) => return Err(format!("cannot read {}: {err}", path.display())),
        };
        Ok(Self {
            settings,
            dir: writable.then(|| dir.to_owned()),
            list: RwLock::new(list),
        })
    }

    /// The subject a request with the API key `token` signs in as, if API keys are on and the key is live.
    #[must_use]
    pub fn sign_in(&self, layer: &Layer, token: &str) -> Option<Subject> {
        if !self.settings.enabled {
            return None;
        }
        let list = self.list.read().unwrap_or_else(PoisonError::into_inner);
        let found = apitoken::find(&list, token, now())?;
        Some(layer.security.token_subject(found))
    }

    fn save(&self, list: &[ApiToken]) -> io::Result<()> {
        let Some(dir) = &self.dir else {
            return Err(io::Error::other("not in a cluster"));
        };
        store::write_private(dir, FILE, &serde_json::to_vec_pretty(list)?)
    }
}

/// `/_plugins/_security/api/apitokens[/{id}]`, as the plugin's `ApiTokenAction` answers it.
pub async fn handle(
    layer: &Layer,
    subject: &Subject,
    id: Option<&str>,
    request: Request,
) -> Response {
    if !api::has_api_access(layer, subject, Some("apitokens")) {
        let message =
            "No permission to access REST API: User does not have required security API access";
        audit::rest_privilege(Some(message));
        return api::reply(&Reply::forbidden(message));
    }
    audit::rest_privilege(None);
    let tokens = &layer.tokens;
    if !tokens.settings.enabled {
        return api::reply(&Reply::forbidden("API tokens are not enabled."));
    }
    let method = request.method().clone();
    let changes = matches!(
        (&method, id),
        (&Method::POST, None) | (&Method::DELETE, Some(_))
    );
    if changes && tokens.dir.is_none() {
        return error_reply(
            400,
            "API keys cannot be created or revoked in a cluster yet: a key would sign in on one node only",
        );
    }
    match (&method, id) {
        (&Method::GET, None) => {
            let list = tokens.list.read().unwrap_or_else(PoisonError::into_inner);
            let listed: Vec<Value> = list.iter().map(ApiToken::listed).collect();
            (StatusCode::OK, render::json(&Value::from(listed), false)).into_response()
        }
        (&Method::POST, None) => {
            let body = match api::json_body(request).await {
                Ok(body) => body,
                Err(refused) => return refused,
            };
            let _one_at_a_time = layer.writes.lock().await;
            create(tokens, &body, &subject.user.name)
        }
        (&Method::DELETE, Some(id)) => {
            let _one_at_a_time = layer.writes.lock().await;
            revoke(tokens, id)
        }
        _ => error::no_handler_sync(&method, request.uri()).into_response(),
    }
}

fn create(tokens: &Tokens, body: &Value, by: &str) -> Response {
    let made = CreateRequest::parse(body).and_then(|request| {
        let list = tokens.list.read().unwrap_or_else(PoisonError::into_inner);
        apitoken::create(&list, request, tokens.settings, now(), Some(by.to_owned()))
    });
    let made = match made {
        Ok(made) => made,
        Err((status, message)) => return error_reply(status, &message),
    };
    let mut list = tokens.list.write().unwrap_or_else(PoisonError::into_inner);
    let mut changed = list.clone();
    changed.push(made.stored.clone());
    if let Err(err) = tokens.save(&changed) {
        tracing::error!("cannot save the API keys: {err}");
        return error_reply(500, &format!("Failed to create token: {err}"));
    }
    *list = changed;
    audit::compliance::api_token_written(
        &json!({"action": "created", "token_name": made.stored.name}).to_string(),
    );
    let body = json!({"id": made.stored.id, "token": made.token});
    (StatusCode::OK, render::json(&body, false)).into_response()
}

fn revoke(tokens: &Tokens, id: &str) -> Response {
    let mut list = tokens.list.write().unwrap_or_else(PoisonError::into_inner);
    let mut changed = list.clone();
    if let Err((status, message)) = apitoken::revoke(&mut changed, id, now()) {
        return error_reply(status, &message);
    }
    if let Err(err) = tokens.save(&changed) {
        tracing::error!("cannot save the API keys: {err}");
        return error_reply(500, &format!("Failed to delete token: {err}"));
    }
    *list = changed;
    audit::compliance::api_token_written(&json!({"action": "revoked", "token_id": id}).to_string());
    let body = json!({"message": format!("Token {id} revoked successfully.")});
    (StatusCode::OK, render::json(&body, false)).into_response()
}

/// The plugin's error answer of this API: `{"error": …}`.
fn error_reply(status: u16, message: &str) -> Response {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, render::json(&json!({"error": message}), false)).into_response()
}

/// Now, in epoch milliseconds.
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        })
}
