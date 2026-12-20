//! Users, roles and permissions in front of the API (ADR 0032), when `security.enabled` is on, as it is by default
//! (ADR 0038): the HTTP side of the `edgewit-security` crate.
//!
//! Every request but `/_plugins/_security/health` needs HTTP Basic credentials of an internal user (401 otherwise, as
//! OpenSearch answers), `GET /` and `GET /_cluster/health` included. The permission its endpoint needs
//! ([`edgewit_security::action::classify`]) must be granted by the user's roles, or the answer is OpenSearch's 403
//! `security_exception`, `no permissions for [<actions>] and User [name=…, backend_roles=[…], requestedTenant=null]`.
//! Requests that name indices in their body are checked item by item ([`bodies`]); the security plugin's endpoints are
//! answered here ([`api`]).

pub mod api;
pub mod bodies;
pub mod indices;
pub mod restrictions;
pub mod store;
#[cfg(test)]
mod tests;
pub mod warnings;

use std::{
    collections::BTreeSet,
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Instant,
};

use axum::{
    Router,
    extract::{ConnectInfo, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use edgewit_core::engine::Engine;
use edgewit_security::{
    Security, Subject,
    action::{Access, Required, classify},
    lockout::Lockout,
    user::User,
};
use tokio::sync::Semaphore;

use crate::{config, error::OpenSearchError};

/// The environment variable with the password of the `admin` user created on the first start (spec §6).
pub const INITIAL_ADMIN_ENV: &str = "EDGEWIT_INITIAL_ADMIN_PASSWORD";

/// OpenSearch's name for [`INITIAL_ADMIN_ENV`], read when Edgewit's own is not set.
pub const OPENSEARCH_INITIAL_ADMIN_ENV: &str = "OPENSEARCH_INITIAL_ADMIN_PASSWORD";

/// The initial admin password from the environment read by `var`: Edgewit's variable, else OpenSearch's. An empty
/// value counts as unset.
pub fn initial_admin_password(var: impl Fn(&str) -> Option<String>) -> Option<String> {
    [INITIAL_ADMIN_ENV, OPENSEARCH_INITIAL_ADMIN_ENV]
        .into_iter()
        .filter_map(var)
        .find(|password| !password.is_empty())
}

/// The signed-in user, put in the request's extensions for handlers that tie state to a user (a scroll's owner).
#[derive(Clone)]
pub struct Caller(pub Arc<Subject>);

/// The name of the signed-in user, when security is on.
#[must_use]
pub fn user_name(caller: Option<&Caller>) -> Option<String> {
    caller.map(|caller| caller.0.user.name.clone())
}

/// The challenge OpenSearch's security plugin sends with a 401.
const CHALLENGE: &str = r#"Basic realm="OpenSearch Security""#;

/// How many bcrypt checks run at once. Each takes about a quarter of a second of one core; a burst of wrong passwords
/// then waits here instead of taking every core from searches and writes.
const CONCURRENT_CHECKS: usize = 2;

/// What the security layer works with.
pub struct Layer {
    pub security: Arc<Security>,
    pub engine: Arc<Engine>,
    pub store: store::Store,
    /// `security.restapi_roles_enabled`.
    pub restapi_roles: Vec<String>,
    checks: Semaphore,
    /// Failed logins per client address.
    lockout: Lockout,
    /// Changes through the REST API run one at a time.
    writes: tokio::sync::Mutex<()>,
    /// The sidecar plugins, whose paths need [`crate::plugins::action`] (ADR 0051).
    plugins: Vec<String>,
}

impl Layer {
    #[must_use]
    pub fn new(
        security: Arc<Security>,
        engine: Arc<Engine>,
        store: store::Store,
        settings: &config::security::Security,
    ) -> Self {
        Self {
            security,
            engine,
            store,
            restapi_roles: settings.restapi_roles_enabled.clone(),
            checks: Semaphore::new(CONCURRENT_CHECKS),
            lockout: Lockout::default(),
            writes: tokio::sync::Mutex::new(()),
            plugins: Vec::new(),
        }
    }

    /// This layer, checking the paths of the sidecar plugins `names` with [`crate::plugins::action`].
    #[must_use]
    pub fn with_plugins(mut self, names: Vec<String>) -> Self {
        self.plugins = names;
        self
    }

    /// The user the request's `Authorization` header names, if its password is right.
    pub async fn authenticate(
        &self,
        headers: &HeaderMap,
        host: Option<std::net::IpAddr>,
    ) -> Option<Arc<Subject>> {
        let (name, password) = basic(headers.get(header::AUTHORIZATION)?)?;
        if let Some(subject) = self.security.cached(&name, &password, host) {
            return Some(subject);
        }
        let _permit = self.checks.acquire().await.ok()?;
        let security = Arc::clone(&self.security);
        tokio::task::spawn_blocking(move || security.authenticate(&name, &password, host))
            .await
            .ok()
            .flatten()
    }

    /// Checks the permissions `required` names, but not its body.
    ///
    /// # Errors
    ///
    /// The 403 naming every permission the subject lacks.
    pub fn check(&self, subject: &Subject, required: &Required) -> Result<(), OpenSearchError> {
        let mut missing = BTreeSet::new();
        for action in &required.cluster {
            if !subject.privileges.allows_cluster(action) {
                missing.insert(*action);
            }
        }
        let catalog = self.engine.catalog();
        for (action, expression) in &required.indices {
            missing.extend(indices::missing(
                catalog,
                &subject.privileges,
                action,
                expression,
                required.creates,
            ));
        }
        if missing.is_empty() {
            Ok(())
        } else {
            Err(forbidden(missing, &subject.user))
        }
    }
}

/// The 403 for `actions` the `user` lacks, worded as OpenSearch words it.
#[must_use]
pub fn forbidden<'a>(actions: impl IntoIterator<Item = &'a str>, user: &User) -> OpenSearchError {
    let actions: Vec<&str> = actions.into_iter().collect();
    OpenSearchError::security(format!(
        "no permissions for [{}] and {user}",
        actions.join(", ")
    ))
}

/// `router` behind the security layer: every route and the fallback.
pub fn protect(router: Router, layer: Arc<Layer>) -> Router {
    router.layer(middleware::from_fn_with_state(layer, require))
}

async fn require(State(layer): State<Arc<Layer>>, mut request: Request, next: Next) -> Response {
    let access = classify(request.method().as_str(), request.uri().path());
    if let Access::SecurityApi(rest) = &access
        && matches!(rest.as_slice(), [only] if only == "health")
    {
        return api::health(request.method());
    }
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0);
    let client = peer.map(|peer| peer.ip());
    // A blocked client's password is not even checked, so it cannot keep the bcrypt checks busy either.
    if client.is_some_and(|client| layer.lockout.is_blocked(client, Instant::now())) {
        return unauthorized();
    }
    let Some(subject) = layer.authenticate(request.headers(), client).await else {
        // A wrong password, an unknown user or a malformed header; never the password itself. The name is the
        // client's text, so it is logged escaped.
        let name = request
            .headers()
            .get(header::AUTHORIZATION)
            .map(|value| basic(value).map(|(name, _)| name));
        if let Some(name) = name {
            let peer = peer.map_or_else(|| "unknown".to_owned(), |peer| peer.ip().to_string());
            if let Some(name) = name {
                tracing::warn!("failed login for user {name:?} from {peer}");
            } else {
                tracing::warn!("failed login with a malformed Authorization header from {peer}");
            }
            if let Some(client) = client {
                count_failure(&layer.lockout, client);
            }
        }
        return unauthorized();
    };
    request
        .extensions_mut()
        .insert(Caller(Arc::clone(&subject)));
    if let Some(name) = crate::plugins::owner(&layer.plugins, request.uri().path()) {
        let action = crate::plugins::action(request.method(), name);
        if !subject.privileges.allows_cluster(&action) {
            return forbidden([action.as_str()], &subject.user).into_response();
        }
        return next.run(request).await;
    }
    match access {
        Access::SecurityApi(rest) => api::handle(&layer, &subject, peer, &rest, request).await,
        Access::Check(required) => {
            if let Err(err) = layer
                .check(&subject, &required)
                .and_then(|()| restrictions::refuse(layer.engine.catalog(), &subject, &required))
            {
                return err.into_response();
            }
            match required.body {
                Some(body) => bodies::check(&layer, &subject, &body, request, next).await,
                None => next.run(request).await,
            }
        }
    }
}

/// Counts a failed login of `client` in `lockout`, and logs when that blocks it.
pub fn count_failure(lockout: &Lockout, client: IpAddr) {
    if lockout.fail(client, Instant::now()) {
        tracing::warn!(
            "blocking {client} for {} s after {} failed logins",
            edgewit_security::lockout::BLOCK_EXPIRY.as_secs(),
            edgewit_security::lockout::ALLOWED_TRIES
        );
    }
}

/// The user name and password of an HTTP Basic `Authorization` header. The scheme is case-insensitive.
fn basic(value: &HeaderValue) -> Option<(String, String)> {
    let (scheme, credentials) = value.to_str().ok()?.trim().split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("basic") {
        return None;
    }
    let decoded = String::from_utf8(STANDARD.decode(credentials.trim()).ok()?).ok()?;
    let (name, password) = decoded.split_once(':')?;
    Some((name.to_owned(), password.to_owned()))
}

/// OpenSearch's 401: a plain-text `Unauthorized` and a Basic challenge.
fn unauthorized() -> Response {
    let mut response = (StatusCode::UNAUTHORIZED, "Unauthorized").into_response();
    response.headers_mut().insert(
        header::WWW_AUTHENTICATE,
        HeaderValue::from_static(CHALLENGE),
    );
    response
}
