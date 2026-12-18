//! Token auth (spec §6, ADR 0010): off by default; when on, every request but `GET /` and `GET /_cluster/health`
//! needs the token, as `Authorization: Bearer <token>` or as the password of HTTP Basic.

use std::{fmt, fs, net::SocketAddr, sync::Arc};

use axum::{
    Router,
    extract::{Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use subtle::ConstantTimeEq;

use crate::config::Auth;

/// The variable that may hold the token instead of `auth.token_file`.
pub const TOKEN_ENV: &str = "EDGEWIT_AUTH_TOKEN";

/// The challenges sent with every 401. OpenSearch's security plugin sends `Basic`; `Bearer` names the other form.
const CHALLENGES: [&str; 2] = [r#"Basic realm="Edgewit""#, r#"Bearer realm="Edgewit""#];

/// What a request must present. Its `Debug` never shows the token.
#[derive(Clone)]
pub struct Guard {
    token: Vec<u8>,
    basic_username: String,
}

impl fmt::Debug for Guard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Guard")
            .field("token", &"<redacted>")
            .field("basic_username", &self.basic_username)
            .finish()
    }
}

impl Guard {
    /// The guard for `auth`, or `None` when auth is disabled. The token comes from `auth.token_file` or from
    /// `env_token` (the value of [`TOKEN_ENV`]); surrounding whitespace, such as a file's final newline, is dropped.
    ///
    /// # Errors
    ///
    /// When auth is enabled and the token is missing, set both ways, empty or in an unreadable file. The message never
    /// contains the token.
    pub fn load(auth: &Auth, env_token: Option<String>) -> Result<Option<Self>, String> {
        if !auth.enabled {
            return Ok(None);
        }
        let token = match (&auth.token_file, env_token) {
            (Some(_), Some(_)) => {
                return Err(format!(
                    "auth.token_file and {TOKEN_ENV} are both set: set only one"
                ));
            }
            (Some(path), None) => fs::read_to_string(path)
                .map_err(|err| format!("cannot read auth.token_file {}: {err}", path.display()))?,
            (None, Some(token)) => token,
            (None, None) => {
                return Err(format!(
                    "auth.enabled is true but there is no token: set auth.token_file or {TOKEN_ENV}"
                ));
            }
        };
        let token = token.trim();
        if token.is_empty() {
            return Err("the auth token is empty".to_owned());
        }
        Ok(Some(Self {
            token: token.as_bytes().to_vec(),
            basic_username: auth.basic_username.clone(),
        }))
    }

    /// Whether the `Authorization` header carries the token. The token is compared in constant time; only its length
    /// may show in the timing.
    #[must_use]
    pub fn allows(&self, authorization: Option<&HeaderValue>) -> bool {
        let Some((scheme, credentials)) = authorization
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().split_once(' '))
        else {
            return false;
        };
        let credentials = credentials.trim();
        if scheme.eq_ignore_ascii_case("bearer") {
            self.is_token(credentials.as_bytes())
        } else if scheme.eq_ignore_ascii_case("basic") {
            let Ok(decoded) = STANDARD.decode(credentials) else {
                return false;
            };
            let Some(colon) = decoded.iter().position(|&byte| byte == b':') else {
                return false;
            };
            let (username, password) = (&decoded[..colon], &decoded[colon + 1..]);
            // `&`, not `&&`: the token check runs whatever the user name.
            (username == self.basic_username.as_bytes()) & self.is_token(password)
        } else {
            false
        }
    }

    /// The `Authorization` header that carries the token, for requests between the nodes of a cluster (ADR 0022).
    /// It is marked sensitive, so it is never logged.
    #[must_use]
    pub fn authorization(&self) -> Option<HeaderValue> {
        let mut value =
            HeaderValue::from_bytes(&[b"Bearer ".as_slice(), &self.token].concat()).ok()?;
        value.set_sensitive(true);
        Some(value)
    }

    fn is_token(&self, candidate: &[u8]) -> bool {
        self.token.ct_eq(candidate).into()
    }
}

/// `router` behind `guard`: every route and the fallback, so an unknown path without a token is a 401 too.
pub fn protect(router: Router, guard: Guard) -> Router {
    router.layer(middleware::from_fn_with_state(Arc::new(guard), require))
}

/// The two endpoints open without a token (spec §6): what a load balancer or health check needs.
fn is_open(method: &Method, path: &str) -> bool {
    method == Method::GET && matches!(path, "/" | "/_cluster/health")
}

async fn require(State(guard): State<Arc<Guard>>, request: Request, next: Next) -> Response {
    if is_open(request.method(), request.uri().path())
        || guard.allows(request.headers().get(header::AUTHORIZATION))
    {
        next.run(request).await
    } else {
        unauthorized()
    }
}

/// OpenSearch's security plugin answers a missing or wrong credential with a plain-text `Unauthorized` and a
/// `WWW-Authenticate` challenge.
fn unauthorized() -> Response {
    let mut response = (StatusCode::UNAUTHORIZED, "Unauthorized").into_response();
    let headers = response.headers_mut();
    for challenge in CHALLENGES {
        headers.append(
            header::WWW_AUTHENTICATE,
            HeaderValue::from_static(challenge),
        );
    }
    response
}

/// The startup warning for auth disabled on an address other machines can reach (spec §6), if any.
#[must_use]
pub fn exposure_warning(auth: &Auth, bind: SocketAddr) -> Option<String> {
    (!auth.enabled && !bind.ip().is_loopback()).then(|| {
        format!("auth is disabled and {bind} is not a loopback address: anyone who can reach it can read and change every index")
    })
}

/// The startup warnings for this `auth`, `bind` and whether HTTPS is on.
#[must_use]
pub fn startup_warnings(auth: &Auth, bind: SocketAddr, tls: bool) -> Vec<String> {
    let cleartext = (!tls).then(|| cleartext_warning(auth, bind)).flatten();
    [exposure_warning(auth, bind), cleartext]
        .into_iter()
        .flatten()
        .collect()
}

/// A warning when the token would cross the network unencrypted: auth on, a non-loopback `bind` and no `tls.*`.
#[must_use]
pub fn cleartext_warning(auth: &Auth, bind: SocketAddr) -> Option<String> {
    (auth.enabled && !bind.ip().is_loopback()).then(|| {
        format!("tls is off and {bind} is not a loopback address: the token crosses the network unencrypted; set tls.cert_file and tls.key_file, or put a TLS proxy in front")
    })
}

/// A warning when the cluster transport on `transport` is reachable from other machines without mutual TLS
/// (`transport.tls.*`): the transport accepts Raft messages and joins, so whoever can reach it, or holds the token
/// when auth is on, can join the cluster as a node.
#[must_use]
pub fn transport_warning(auth: &Auth, transport: SocketAddr, mutual_tls: bool) -> Option<String> {
    if mutual_tls || transport.ip().is_loopback() {
        return None;
    }
    let who = if auth.enabled {
        "anyone with the API token can join the cluster as a node, and the token crosses the network unencrypted"
    } else {
        "anyone who can reach it can join the cluster as a node and read or change every index"
    };
    Some(format!(
        "transport.tls is off and the transport on {transport} is not a loopback address: {who}; set \
         transport.tls.cert_file, transport.tls.key_file and transport.tls.ca_file"
    ))
}

#[cfg(test)]
mod tests;
