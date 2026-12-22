//! API keys, as the security plugin has them since OpenSearch 3.7
//! (<https://docs.opensearch.org/latest/security/access-control/api-keys/>): long-lived tokens with their own cluster
//! and index permissions, sent as `Authorization: ApiKey os_…`. A token is shown once, when it is created; only the
//! standard base64 of its SHA-256 is kept. A request with a token runs as the user `token:<name>`.
//!
//! The rules here are the plugin's `ApiTokenAction` and `ApiTokenRepository`; the server stores the tokens and answers
//! `/_plugins/_security/api/apitokens`.

use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use ring::{
    digest::{SHA256, digest},
    rand::{SecureRandom, SystemRandom},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{
    model::{self, Role},
    user::User,
};

/// What every token starts with.
pub const PREFIX: &str = "os_";

/// What the name of a token's user starts with: `token:<name>`.
pub const USER_PREFIX: &str = "token:";

/// The plugin's answer when a token calls the security REST API.
pub const DENIED: &str = "API tokens cannot be used to call the Security REST API";

/// `config.dynamic.api_tokens` of the plugin's `config.yml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub enabled: bool,
    /// The most tokens, revoked ones included, as the plugin counts them.
    pub max_tokens: usize,
    /// The longest a token may live; 0 allows tokens that never expire.
    pub max_duration_seconds: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            max_tokens: 100,
            max_duration_seconds: 7_776_000,
        }
    }
}

/// A token's index permissions, as the plugin names them (`index_pattern`, not `index_patterns`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct IndexPermission {
    pub index_pattern: Vec<String>,
    pub allowed_actions: Vec<String>,
}

/// A stored token: never the token itself, only its hash.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiToken {
    pub id: String,
    pub name: String,
    pub token_hash: String,
    pub cluster_permissions: Vec<String>,
    pub index_permissions: Vec<IndexPermission>,
    /// When it was created, in epoch milliseconds.
    pub iat: i64,
    /// When it expires, in epoch milliseconds; 0 never.
    pub expires_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
}

impl ApiToken {
    /// Whether the token can sign in at `now` (epoch milliseconds).
    #[must_use]
    pub fn is_live(&self, now: i64) -> bool {
        self.revoked_at.is_none() && (self.expires_at == 0 || now <= self.expires_at)
    }

    /// The role its permissions make.
    #[must_use]
    pub fn role(&self) -> Role {
        Role {
            cluster_permissions: self.cluster_permissions.clone(),
            index_permissions: self
                .index_permissions
                .iter()
                .map(|grant| model::IndexPermission {
                    index_patterns: grant.index_pattern.clone(),
                    allowed_actions: grant.allowed_actions.clone(),
                    ..model::IndexPermission::default()
                })
                .collect(),
            ..Role::default()
        }
    }

    /// The user a request with the token runs as.
    #[must_use]
    pub fn user(&self) -> User {
        User {
            name: format!("{USER_PREFIX}{}", self.name),
            backend_roles: Vec::new(),
            attributes: std::collections::BTreeMap::new(),
            security_roles: Vec::new(),
        }
    }

    /// The token as `GET …/apitokens` lists it: without its hash.
    #[must_use]
    pub fn listed(&self) -> Value {
        let mut listed = Map::new();
        listed.insert("id".to_owned(), Value::from(self.id.as_str()));
        listed.insert("name".to_owned(), Value::from(self.name.as_str()));
        listed.insert("iat".to_owned(), Value::from(self.iat));
        listed.insert("expires_at".to_owned(), Value::from(self.expires_at));
        listed.insert(
            "cluster_permissions".to_owned(),
            Value::from(self.cluster_permissions.clone()),
        );
        listed.insert(
            "index_permissions".to_owned(),
            serde_json::to_value(&self.index_permissions).unwrap_or_default(),
        );
        if let Some(revoked_at) = self.revoked_at {
            listed.insert("revoked_at".to_owned(), Value::from(revoked_at));
        }
        if let Some(created_by) = &self.created_by {
            listed.insert("created_by".to_owned(), Value::from(created_by.as_str()));
        }
        Value::Object(listed)
    }
}

/// Whether `user` signed in with a token. An internal user's name cannot hold the `:` of `token:`, since HTTP Basic
/// ends the user name at the first `:`.
#[must_use]
pub fn is_token(user: &User) -> bool {
    user.name.starts_with(USER_PREFIX)
}

/// The token of an `Authorization: ApiKey <token>` header value; the scheme is case-insensitive.
#[must_use]
pub fn from_header(value: &str) -> Option<&str> {
    let (scheme, token) = value.trim().split_once(' ')?;
    scheme
        .eq_ignore_ascii_case("apikey")
        .then(|| token.trim())
        .filter(|token| token.starts_with(PREFIX))
}

/// The hash a token is stored and looked up by: the standard base64 of its SHA-256.
#[must_use]
pub fn hash(token: &str) -> String {
    STANDARD.encode(digest(&SHA256, token.as_bytes()))
}

/// The live token whose hash is `token`'s, among `tokens`, at `now`.
#[must_use]
pub fn find<'a>(tokens: &'a [ApiToken], token: &str, now: i64) -> Option<&'a ApiToken> {
    let hashed = hash(token);
    tokens
        .iter()
        .find(|stored| stored.token_hash == hashed && stored.is_live(now))
}

/// Why a request to the API cannot be done: its status and the plugin's message, answered as `{"error": …}`.
pub type Refusal = (u16, String);

/// A token to create, as `POST …/apitokens` asks for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateRequest {
    pub name: String,
    pub cluster_permissions: Vec<String>,
    pub index_permissions: Vec<IndexPermission>,
    /// 0 when not given.
    pub duration_seconds: i64,
}

impl CreateRequest {
    /// Reads `body` as the plugin's `create_api_token_request` parser does.
    ///
    /// # Errors
    ///
    /// The plugin's 400 for an unknown field, a field of the wrong type or a missing name.
    pub fn parse(body: &Value) -> Result<Self, Refusal> {
        let invalid = |message: String| (400, format!("Invalid request: {message}"));
        let parser = "[create_api_token_request]";
        let Some(fields) = body.as_object() else {
            return Err(invalid(format!("{parser} Expected START_OBJECT")));
        };
        let failed = |field: &str| invalid(format!("{parser} failed to parse field [{field}]"));
        let mut request = Self {
            name: String::new(),
            cluster_permissions: Vec::new(),
            index_permissions: Vec::new(),
            duration_seconds: 0,
        };
        let mut named = false;
        for (field, value) in fields {
            match field.as_str() {
                "name" => {
                    value
                        .as_str()
                        .ok_or_else(|| failed(field))?
                        .clone_into(&mut request.name);
                    named = true;
                }
                "cluster_permissions" => {
                    request.cluster_permissions =
                        serde_json::from_value(value.clone()).map_err(|_| failed(field))?;
                }
                "index_permissions" => {
                    request.index_permissions =
                        serde_json::from_value(value.clone()).map_err(|_| failed(field))?;
                }
                "duration_seconds" => {
                    request.duration_seconds = value.as_i64().ok_or_else(|| failed(field))?;
                }
                other => return Err(invalid(format!("{parser} unknown field [{other}]"))),
            }
        }
        if !named {
            return Err(invalid("Required [name]".to_owned()));
        }
        Ok(request)
    }
}

/// A new token: what to store, and the token itself, shown once.
#[derive(Debug)]
pub struct Created {
    pub stored: ApiToken,
    pub token: String,
}

/// Creates the token `request` asks for among `tokens`, at `now` (epoch milliseconds), by `created_by`.
///
/// # Errors
///
/// The plugin's 400 for a missing, malformed or taken name or a duration out of bounds, its 429 when `settings` allow
/// no more tokens, and a 500 when the system gives no random bytes.
pub fn create(
    tokens: &[ApiToken],
    request: CreateRequest,
    settings: Settings,
    now: i64,
    created_by: Option<String>,
) -> Result<Created, Refusal> {
    let name = request.name;
    if name.is_empty() {
        return Err((400, "Token name is required.".to_owned()));
    }
    if !name
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    {
        return Err((
            400,
            "Token name must contain only alphanumeric characters, hyphens, and underscores."
                .to_owned(),
        ));
    }
    // The plugin looks among the tokens it keeps for signing in: a revoked token's name can be taken again.
    if tokens
        .iter()
        .any(|token| token.revoked_at.is_none() && token.name == name)
    {
        return Err((400, format!("A token with name '{name}' already exists.")));
    }
    if tokens.len() >= settings.max_tokens {
        return Err((
            429,
            format!(
                "Maximum limit of {} API tokens reached. Please delete existing tokens before creating new ones.",
                settings.max_tokens
            ),
        ));
    }
    let expires_at = expiry(request.duration_seconds, settings.max_duration_seconds, now)?;
    let (Some(secret), Some(id)) = (random::<32>(), random::<15>()) else {
        return Err((500, "Failed to create token: no random bytes".to_owned()));
    };
    let token = format!("{PREFIX}{}", URL_SAFE_NO_PAD.encode(secret));
    let stored = ApiToken {
        id: URL_SAFE_NO_PAD.encode(id),
        name,
        token_hash: hash(&token),
        cluster_permissions: request.cluster_permissions,
        index_permissions: request.index_permissions,
        iat: now,
        expires_at,
        revoked_at: None,
        created_by,
    };
    Ok(Created { stored, token })
}

/// When a token asked to live `duration` seconds from `now` expires, in epoch milliseconds; 0 never.
fn expiry(duration: i64, max: u64, now: i64) -> Result<i64, Refusal> {
    if duration == 0 {
        if max > 0 {
            return Err((
                400,
                format!("Non-expiring tokens are not allowed. Maximum duration is {max} seconds."),
            ));
        }
        return Ok(0);
    }
    let Ok(seconds) = u64::try_from(duration) else {
        return Err((400, "Token duration must be positive.".to_owned()));
    };
    if max > 0 && seconds > max {
        return Err((
            400,
            format!("Token duration exceeds the maximum allowed duration of {max} seconds."),
        ));
    }
    Ok(now.saturating_add(duration.saturating_mul(1000)))
}

/// Revokes the token `id` among `tokens` at `now`. A revoked token stays listed, with `revoked_at`.
///
/// # Errors
///
/// The plugin's 500 when no token has the id, as its update of a missing document fails.
pub fn revoke(tokens: &mut [ApiToken], id: &str, now: i64) -> Result<(), Refusal> {
    let Some(token) = tokens.iter_mut().find(|token| token.id == id) else {
        return Err((
            500,
            format!("Failed to delete token: [{id}]: document missing"),
        ));
    };
    token.revoked_at = Some(now);
    Ok(())
}

/// `N` random bytes from the system's secure generator, if it gives them.
fn random<const N: usize>() -> Option<[u8; N]> {
    let mut bytes = [0_u8; N];
    SystemRandom::new().fill(&mut bytes).ok()?;
    Some(bytes)
}

#[cfg(test)]
mod tests;
