//! Users, roles and permissions in front of the API (ADR 0032), when `security.enabled` is on, as it is by default
//! (ADR 0038): the HTTP side of the `edgewit-security` crate.
//!
//! Every request but `/_plugins/_security/{health,whoami}` needs credentials ([`sign_in`]; 401 otherwise, as OpenSearch
//! answers), `GET /` and `GET /_cluster/health` included. The permission its endpoint needs
//! ([`edgewit_security::action::classify`]) must be granted by the user's roles, or the answer is OpenSearch's 403
//! `security_exception`, `no permissions for [<actions>] and User [name=…, backend_roles=[…], requestedTenant=null]`.
//! Requests that name indices in their body are checked item by item ([`bodies`]); the security plugin's endpoints are
//! answered here ([`api`]).

pub mod api;
pub mod audit;
pub mod audit_api;
pub mod bodies;
mod cache_api;
mod certificates_api;
mod config_api;
mod connection_api;
pub mod dashboards_api;
pub mod directory;
pub mod fetch;
pub mod identity;
pub mod indices;
mod issue;
mod negotiate;
pub(crate) mod on_behalf;
pub mod permitted;
pub mod provider;
mod proxied;
pub mod restrictions;
pub mod saml;
pub mod sign_in;
pub mod store;
pub mod tenancy;
#[cfg(test)]
mod tests;
pub mod tokens;
pub mod warnings;

use std::{collections::BTreeSet, net::SocketAddr, sync::Arc, time::Instant};

use axum::{
    Router,
    extract::{ConnectInfo, Request, State},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use edgewit_core::engine::Engine;
use edgewit_security::{
    Security, Subject,
    action::{Access, Required, classify},
    authc::Authc,
    lockout::Lockout,
    user::User,
};
use tokio::sync::Semaphore;

use self::sign_in::SignedIn;
use crate::{config, error::OpenSearchError, node::Node, tls::renew::Certificates};

/// The action of a search.
pub(crate) const SEARCH: &str = "indices:data/read/search";

/// The action of freeing points in time.
pub(crate) const DELETE_PIT: &str = "indices:data/read/point_in_time/delete";

/// The action of showing the segments that points in time hold.
pub(crate) const PIT_SEGMENTS: &str = "indices:monitor/point_in_time/segments";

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

/// On a request of the node itself: the user it is for, who is not asked to sign in. A client cannot send it.
#[derive(Clone)]
pub(crate) struct RunAs(pub Arc<Subject>);

/// The name of the signed-in user, when security is on.
#[must_use]
pub fn user_name(caller: Option<&Caller>) -> Option<String> {
    caller.map(|caller| caller.0.user.name.clone())
}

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
    /// How users sign in: the domains of `config.yml` (ADR 0172).
    pub authc: Authc,
    /// `cluster.name`, which the tokens on behalf of users name as their issuer (ADR 0399).
    cluster_name: String,
    /// The certificates of this node (ADR 0399).
    certificates: Option<Arc<Certificates>>,
    /// The keys of the identity providers among them (ADR 0173).
    providers: provider::Providers,
    /// The directories among them (ADR 0192).
    directories: directory::Directories,
    /// The SAML identity providers among them (ADR 0193).
    services: saml::Services,
    /// This service in Kerberos (ADR 0313).
    acceptor: Option<edgewit_security::kerberos::Acceptor>,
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
            authc: Authc::default(),
            cluster_name: String::new(),
            certificates: None,
            providers: provider::Providers::default(),
            directories: directory::Directories::default(),
            services: saml::Services::default(),
            acceptor: None,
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
        self.forget();
    }

    /// Forgets who signed in, and the roles directories gave them.
    fn forget(&self) {
        self.security.forget();
        self.directories.forget();
    }

    /// This layer, signing users in as `authc` says (ADR 0172).
    ///
    /// # Errors
    ///
    /// A certificate or a key for the connection to an identity provider or a directory that cannot be read, or a keytab
    /// that `kerberos` does not name or that cannot be used.
    pub fn with_authc(
        mut self,
        authc: Authc,
        kerberos: &config::security::Kerberos,
    ) -> Result<Self, String> {
        self.acceptor = negotiate::acceptor(&authc, kerberos)?;
        self.providers = provider::Providers::new(&authc)?;
        self.services = saml::Services::new(&authc)?;
        self.directories = directory::Directories::new(&authc)?;
        self.authc = authc;
        Ok(self)
    }

    /// This layer in front of `node`.
    #[must_use]
    pub fn on_node(mut self, node: &Node) -> Self {
        node.cluster_name.clone_into(&mut self.cluster_name);
        self.certificates.clone_from(&node.certificates);
        self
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
    let router = Router::new()
        .fallback_service(router)
        .layer(middleware::from_fn_with_state(layer, require));
    crate::opaque_id::layer(router)
}

async fn require(State(layer): State<Arc<Layer>>, mut request: Request, next: Next) -> Response {
    let access = classify(request.method().as_str(), request.uri().path());
    if let Access::SecurityApi(rest) = &access
        && let Some(answer) = connection_api::without_credentials(rest, &request)
    {
        return answer;
    }
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|info| info.0);
    if let Some(RunAs(subject)) = request.extensions_mut().remove() {
        return authorize(&layer, subject, peer, access, request, next).await;
    }
    let (peer, is_proxied) = match proxied::client(&layer.authc, peer, request.headers()) {
        Ok(client) => client,
        Err(response) => return *response,
    };
    let client = peer.map(|peer| peer.ip());
    // A blocked client's password is not even checked, so it cannot keep the bcrypt checks busy either.
    if client.is_some_and(|client| layer.lockout.is_blocked(client, Instant::now())) {
        return sign_in::refuse_unchecked(&layer.authc);
    }
    let credentials = sign_in::Credentials::take(&layer.authc, &mut request, is_proxied).await;
    let mut scope = layer
        .auditor
        .scope(&request, client.map(|client| client.to_string()));
    let subject = match layer.authenticate(&credentials, client).await {
        Ok(SignedIn::Subject(subject)) => subject,
        Ok(SignedIn::OnBehalf(subject)) => {
            request.extensions_mut().insert(issue::ByToken);
            subject
        }
        Ok(SignedIn::Token(token)) => return api::token(&token),
        Err(refusal) => {
            return sign_in::failed(&layer, scope, peer, request, (credentials, refusal)).await;
        }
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
        Access::SecurityApi(rest) => {
            api::handle(layer, &subject, peer, &rest, (request, next)).await
        }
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
            let (request, required, checked) = decide(layer, &subject, required, request).await;
            let (action, expressions) = main_action(&required);
            if let Err(err) = checked {
                audit::keep_body(request).await;
                audit::missing_privileges_in(action, &expressions);
                return err.into_response();
            }
            audit::granted(action, &expressions);
            let response = match &required.body {
                Some(body) => bodies::check(layer, &subject, body, request, next).await,
                None => next.run(request).await,
            };
            audit::compliance::documents_read(action, response).await
        }
    }
}

/// Whether `subject` may make `request`, which needs `required`. One on indices of which some are forbidden may go on
/// without those (ADR 0362): it and what it needs are answered as they are then.
async fn decide(
    layer: &Layer,
    subject: &Subject,
    required: Required,
    request: Request,
) -> (Request, Required, Result<(), OpenSearchError>) {
    let refuse =
        |required: &Required| restrictions::refuse(layer.engine.catalog(), subject, required);
    let Err(err) = layer
        .check(subject, &required)
        .and_then(|()| refuse(&required))
    else {
        return (request, required, Ok(()));
    };
    let (mut request, of_pit) = bodies::names_pit(request, main_action(&required).0).await;
    let on_cluster = allows_on_cluster(layer, subject, &required);
    if of_pit {
        let may = on_cluster || required.indices.is_empty();
        return (request, required, if may { Ok(()) } else { Err(err) });
    }
    let narrowed = on_cluster
        .then(|| permitted::leave_out(layer, subject, &required, &mut request))
        .flatten();
    match narrowed {
        Some(narrowed) => {
            let allowed = refuse(&narrowed);
            (request, narrowed, allowed)
        }
        None => (request, required, Err(err)),
    }
}

/// Whether `subject` has the cluster permissions of `required`.
fn allows_on_cluster(layer: &Layer, subject: &Subject, required: &Required) -> bool {
    let of_cluster = Required {
        indices: Vec::new(),
        ..required.clone()
    };
    layer.check(subject, &of_cluster).is_ok()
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
