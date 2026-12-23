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
pub mod audit;
pub mod audit_api;
pub mod bodies;
pub mod dashboards_api;
pub mod identity;
pub mod indices;
pub(crate) mod on_behalf;
pub mod restrictions;
pub mod store;
pub mod tenancy;
#[cfg(test)]
mod tests;
pub mod tokens;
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
    apitoken,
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
    /// Failed logins per client address, those the other nodes of a cluster saw included (ADR 0170).
    pub(crate) lockout: Lockout,
    /// Changes through the REST API run one at a time.
    writes: tokio::sync::Mutex<()>,
    /// The sidecar plugins, whose paths need [`crate::plugins::action`] (ADR 0051).
    plugins: Vec<String>,
    /// Audit logging (ADR 0076).
    pub auditor: Arc<audit::Auditor>,
    /// API keys (ADR 0089).
    pub tokens: tokens::Tokens,
    /// Dashboards multitenancy (ADR 0091).
    pub dashboards: edgewit_security::tenancy::Dashboards,
    /// The cluster this node is in, whose nodes share the stored security files (ADR 0099).
    pub cluster: std::sync::OnceLock<Arc<crate::cluster::route::Context>>,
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
            auditor: Arc::new(audit::Auditor::off()),
            tokens: tokens::Tokens::off(),
            dashboards: settings.dashboards.settings(),
            cluster: std::sync::OnceLock::new(),
        }
    }

    /// Saves `bytes` as the stored security file `file`: with `local` on a single node, through the cluster state on
    /// every node of a cluster (ADR 0099). Then every node puts it in force.
    ///
    /// # Errors
    ///
    /// The file cannot be written, or the cluster does not take it.
    pub async fn persist(
        &self,
        file: &str,
        bytes: Vec<u8>,
        local: impl FnOnce(&[u8]) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        match self.cluster.get() {
            Some(context) => crate::cluster::shared::send(context, file, bytes).await,
            None => local(&bytes),
        }
    }

    /// Puts the stored security files in force again, once the cluster changed them (ADR 0099). A file that cannot be
    /// read leaves the configuration as it was.
    pub fn reload(&self) {
        match self.store.stored() {
            Ok(Some(config)) => self.security.replace(config),
            Ok(None) => {}
            Err(err) => tracing::error!("cannot reload the security configuration: {err}"),
        }
        match self.store.stored_audit() {
            Ok(Some(config)) => self.auditor.replace(config),
            Ok(None) => {}
            Err(err) => tracing::error!("cannot reload the audit configuration: {err}"),
        }
        if let Err(err) = self.tokens.reload() {
            tracing::error!("cannot reload the API keys: {err}");
        }
    }

    /// This layer, signing in API keys from `tokens` (ADR 0089).
    #[must_use]
    pub fn with_tokens(mut self, tokens: tokens::Tokens) -> Self {
        self.tokens = tokens;
        self
    }

    /// This layer, recording audit events with `auditor` (ADR 0076).
    #[must_use]
    pub fn with_auditor(mut self, auditor: audit::Auditor) -> Self {
        self.auditor = Arc::new(auditor);
        self.engine
            .set_watcher(Arc::new(audit::compliance::Watcher));
        self
    }

    /// This layer, checking the paths of the sidecar plugins `names` with [`crate::plugins::action`].
    #[must_use]
    pub fn with_plugins(mut self, names: Vec<String>) -> Self {
        self.plugins = names;
        self
    }

    /// The user the request's `Authorization` header names, if its password is right, or the API key it holds, if
    /// that is live.
    pub async fn authenticate(
        &self,
        headers: &HeaderMap,
        host: Option<std::net::IpAddr>,
    ) -> Option<Arc<Subject>> {
        let value = headers.get(header::AUTHORIZATION)?;
        if let Some(token) = value.to_str().ok().and_then(apitoken::from_header) {
            return self.tokens.sign_in(self, token).map(Arc::new);
        }
        let (name, password) = basic(value)?;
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
    OpenSearchError::security(no_permissions(&actions, user))
}

fn no_permissions(actions: &[&str], user: &User) -> String {
    format!("no permissions for [{}] and {user}", actions.join(", "))
}

/// `router` behind the security layer: every route and the fallback.
pub fn protect(router: Router, layer: Arc<Layer>) -> Router {
    // Outside the routes, so a request the layer sends to a Dashboards tenant's index (ADR 0091) is routed by its new
    // path.
    Router::new()
        .fallback_service(router)
        .layer(middleware::from_fn_with_state(layer, require))
}

async fn require(State(layer): State<Arc<Layer>>, request: Request, next: Next) -> Response {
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
    let mut scope = layer
        .auditor
        .scope(&request, client.map(|client| client.to_string()));
    let Some(subject) = layer.authenticate(request.headers(), client).await else {
        return failed_login(&layer, scope, peer, request).await;
    };
    let Some(mut scope) = scope.take() else {
        return authorize(&layer, subject, peer, access, request, next).await;
    };
    scope.signed_in(Arc::clone(&subject), Arc::clone(layer.engine.catalog()));
    let (action, checks_items) = match &access {
        Access::Check(required) => (main_action(required).0, required.body.is_some()),
        Access::SecurityApi(_) => ("", false),
    };
    let request = if scope.wants_body_first(action, checks_items) {
        scope.read_body(request).await
    } else {
        request
    };
    scope.authenticated();
    scope
        .run(authorize(&layer, subject, peer, access, request, next))
        .await
}

/// The 401 for a request whose credentials are missing or wrong, logged and counted against its client, and recorded
/// as `FAILED_LOGIN`.
async fn failed_login(
    layer: &Layer,
    scope: Option<audit::Scope>,
    peer: Option<SocketAddr>,
    request: Request,
) -> Response {
    // A wrong password, an unknown user or a malformed header; never the password itself. The name is the client's
    // text, so it is logged escaped.
    let name = request
        .headers()
        .get(header::AUTHORIZATION)
        .map(|value| basic(value).map(|(name, _)| name));
    if let Some(name) = &name {
        let address = peer.map_or_else(|| "unknown".to_owned(), |peer| peer.ip().to_string());
        if let Some(name) = name {
            tracing::warn!("failed login for user {name:?} from {address}");
        } else if request
            .headers()
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(apitoken::from_header)
            .is_some()
        {
            tracing::warn!(
                "failed login with an unknown, expired or revoked API key from {address}"
            );
        } else {
            tracing::warn!("failed login with a malformed Authorization header from {address}");
        }
        if let Some(peer) = peer {
            count_failure(&layer.lockout, peer.ip());
            if let Some(context) = layer.cluster.get() {
                crate::cluster::logins::tell(context, peer.ip());
            }
        }
    }
    if let Some(scope) = scope {
        scope.read_body(request).await;
        scope.failed_login(name.flatten().as_deref());
    }
    unauthorized()
}

/// Runs the request of a signed-in `subject` if its permissions allow it, recording the privilege events of its
/// scope, if any.
async fn authorize(
    layer: &Arc<Layer>,
    subject: Arc<Subject>,
    peer: Option<SocketAddr>,
    access: Access,
    mut request: Request,
    next: Next,
) -> Response {
    request
        .extensions_mut()
        .insert(Caller(Arc::clone(&subject)));
    if let Some(name) = crate::plugins::owner(&layer.plugins, request.uri().path()) {
        let action = crate::plugins::action(request.method(), name);
        if !subject.privileges.allows_cluster(&action) {
            audit::keep_body(request).await;
            audit::missing_privileges(&action, "");
            return forbidden([action.as_str()], &subject.user).into_response();
        }
        audit::granted(&action, &[]);
        return next.run(request).await;
    }
    match access {
        Access::SecurityApi(rest) => api::handle(layer, &subject, peer, &rest, request).await,
        Access::Check(required) => {
            let (action, expressions) = main_action(&required);
            let request = match tenancy::route(layer, &subject, (&required, action), request).await
            {
                tenancy::Routed::Checked(request) => request,
                tenancy::Routed::Refused(response) => return response,
                tenancy::Routed::Allowed(request) => {
                    audit::granted(action, &expressions);
                    let response = next.run(request).await;
                    return audit::compliance::documents_read(action, response).await;
                }
            };
            if let Err(err) = layer
                .check(&subject, &required)
                .and_then(|()| restrictions::refuse(layer.engine.catalog(), &subject, &required))
            {
                audit::keep_body(request).await;
                audit::missing_privileges_in(action, &expressions);
                return err.into_response();
            }
            audit::granted(action, &expressions);
            let response = match required.body {
                Some(body) => bodies::check(layer, &subject, &body, request, next).await,
                None => next.run(request).await,
            };
            audit::compliance::documents_read(action, response).await
        }
    }
}

/// The action a request runs, as audit events name it, and the index expressions it names: the first index
/// permission it needs, or else its first cluster permission.
fn main_action(required: &Required) -> (&'static str, Vec<&str>) {
    match required.indices.first() {
        Some((action, _)) => (
            action,
            required
                .indices
                .iter()
                .filter(|(other, _)| other == action)
                .map(|(_, expression)| expression.as_str())
                .collect(),
        ),
        None => (
            required.cluster.first().copied().unwrap_or_default(),
            Vec::new(),
        ),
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
