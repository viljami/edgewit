//! Audit logging (ADR 0076): the events the security layer records, with the security plugin's categories and fields,
//! sent to the sink `security.audit.type` names ([`sink`]).
//!
//! The layer records the REST events `FAILED_LOGIN` and `AUTHENTICATED` itself. Permission checks are recorded as the
//! plugin records them on its transport layer, for a request from REST: `MISSING_PRIVILEGES` and `GRANTED_PRIVILEGES`
//! with the action and its indices, and `INDEX_EVENT` for a granted `indices:admin/*` action. A denied item of a
//! `_bulk`, `_mget` or `_msearch` is one `MISSING_PRIVILEGES` event of its own. The security REST API's own access check
//! is recorded on the REST layer, as the plugin records it. Compliance events of watched documents are recorded by
//! [`compliance`].
//!
//! While a request runs, its [`Scope`] is in a task-local, so the code that refuses an item or a scroll records the
//! event without the request being passed down to it.

pub mod compliance;
pub mod sink;

use std::{
    sync::{Arc, Mutex, OnceLock, PoisonError, RwLock},
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    body::{Body, Bytes, to_bytes},
    extract::{Query, Request},
    http::HeaderMap,
};
use edgewit_core::{catalog::Catalog, date_render};
use edgewit_security::{
    Subject,
    audit::{AuditConfig, Category, Event, Node, Origin, Rules, event, request_type},
};
use tokio::sync::mpsc;

/// The effective user of a request without credentials.
const NO_USER: &str = "<NONE>";

/// How a user of the security layer signs in: HTTP Basic, as the plugin names its authenticator.
const AUTH_METHOD: &str = "basic";

tokio::task_local! {
    static SCOPE: Arc<Scope>;
}

/// The audit configuration in force and where events go.
pub struct Auditor {
    rules: RwLock<Arc<Rules>>,
    node: Node,
    /// `None` with `security.audit.type = "none"`: nothing is recorded.
    sink: Option<mpsc::Sender<sink::Record>>,
    /// The index name pattern of the `internal_opensearch` sink.
    index: Option<String>,
    /// The body of `COMPLIANCE_EXTERNAL_CONFIG`, until it is recorded.
    external: Mutex<Option<serde_json::Value>>,
}

impl Auditor {
    /// An auditor that records nothing.
    #[must_use]
    pub fn off() -> Self {
        Self {
            rules: RwLock::new(Arc::new(Rules::new(AuditConfig::default()))),
            node: Node::default(),
            sink: None,
            index: None,
            external: Mutex::default(),
        }
    }

    /// An auditor with `config` that sends events of `node` to `sink`.
    #[must_use]
    pub fn new(config: AuditConfig, node: Node, sink: Option<mpsc::Sender<sink::Record>>) -> Self {
        Self {
            rules: RwLock::new(Arc::new(Rules::new(config))),
            node,
            sink,
            index: None,
            external: Mutex::default(),
        }
    }

    /// This auditor, writing to the indices `pattern` names.
    #[must_use]
    pub fn with_index(self, pattern: Option<String>) -> Self {
        Self {
            index: pattern,
            ..self
        }
    }

    /// This auditor, recording `body` as `COMPLIANCE_EXTERNAL_CONFIG` once: now, or when a change of the configuration
    /// turns the event on.
    #[must_use]
    pub fn with_external_config(self, body: serde_json::Value) -> Self {
        let auditor = Self {
            external: Mutex::new(Some(body)),
            ..self
        };
        auditor.record_external_config();
        auditor
    }

    fn record_external_config(&self) {
        if self.sink.is_none() || !self.rules().external_config() {
            return;
        }
        let mut external = self.external.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(body) = external.take() {
            let mut event = self.event(Category::ComplianceExternalConfig, None, None);
            event.0.set("audit_request_body", body.to_string());
            self.record(event);
        }
    }

    /// Whether `index` is the index events are written to now, which compliance logging never watches.
    fn is_audit_index(&self, index: &str) -> bool {
        self.index.as_ref().is_some_and(|pattern| {
            sink::index_name(pattern, now_millis()).eq_ignore_ascii_case(index)
        })
    }

    /// The rules in force.
    #[must_use]
    pub fn rules(&self) -> Arc<Rules> {
        Arc::clone(&self.rules.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// Puts `config` in force, as the audit REST API changes it.
    pub fn replace(&self, config: AuditConfig) {
        *self.rules.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(Rules::new(config));
        self.record_external_config();
    }

    /// Whether events go anywhere.
    #[must_use]
    pub fn is_on(&self) -> bool {
        self.sink.is_some() && self.rules().config().enabled
    }

    /// A new event, stamped now; compliance events have no `layer`, and one no request caused has no `origin`.
    fn event(
        &self,
        category: Category,
        origin: Option<Origin>,
        layer: Option<Origin>,
    ) -> (Event, i64) {
        let millis = now_millis();
        let timestamp = format!(
            "{}+00:00",
            date_render::render("yyyy-MM-dd'T'HH:mm:ss.SSS", millis)
        );
        (
            Event::new(category, origin, layer, &self.node, timestamp),
            millis,
        )
    }

    /// Queues `event`. A full queue drops it with a warning, as the plugin's bounded queue does, rather than holding up
    /// the request.
    fn record(&self, (event, millis): (Event, i64)) {
        let Some(sink) = &self.sink else { return };
        if sink.try_send(sink::Record { millis, event }).is_err() {
            tracing::warn!("audit log queue is full or closed: an audit event was dropped");
        }
    }

    /// The scope of a request, when events are on.
    #[must_use]
    pub fn scope(self: &Arc<Self>, request: &Request, remote: Option<String>) -> Option<Scope> {
        if !self.is_on() {
            return None;
        }
        let uri = request.uri();
        let params = Query::<Vec<(String, String)>>::try_from_uri(uri)
            .map_or_else(|_| Vec::new(), |query| query.0);
        Some(Scope {
            auditor: Arc::clone(self),
            rules: self.rules(),
            method: request.method().as_str().to_owned(),
            path: uri.path().to_owned(),
            params,
            headers: headers(request.headers()),
            remote,
            body: OnceLock::new(),
            subject: None,
            by: None,
            catalog: None,
        })
    }
}

/// The auditor of `node` with the audit configuration `audit`, writing to the sink that `config` names; `internal_opensearch` writes through
/// `api`, this node's API without the security layer.
///
/// # Errors
///
/// The sink's TLS files cannot be read, or its webhook URL is not one.
pub fn start(
    config: &crate::config::Config,
    audit: AuditConfig,
    node: &crate::node::Node,
    api: &axum::Router,
) -> Result<Auditor, String> {
    use crate::config::security::AuditType;
    let settings = &config.security.audit;
    let address = node.publish_address().ip().to_string();
    let node = Node {
        id: node.id.clone(),
        name: node.name.clone(),
        host_address: address.clone(),
        host_name: address,
        cluster_name: node.cluster_name.clone(),
    };
    let index = (settings.kind == AuditType::InternalOpensearch).then(|| settings.index.clone());
    let target = match settings.kind {
        AuditType::None => None,
        AuditType::Debug => Some(sink::Target::Debug),
        AuditType::Log4j => Some(sink::Target::Log4j),
        AuditType::InternalOpensearch => Some(sink::Target::Index {
            pattern: settings.index.clone(),
            api: api.clone(),
        }),
        AuditType::ExternalOpensearch => Some(sink::Target::External {
            pattern: settings.index.clone(),
            external: sink::external::External::new(settings)?,
        }),
        AuditType::Webhook => Some(sink::Target::Webhook(sink::webhook::Webhook::new(
            settings,
        )?)),
    };
    Ok(Auditor::new(audit, node, target.map(sink::spawn))
        .with_index(index)
        .with_external_config(config.audited.clone()))
}

/// What one request's events show.
pub struct Scope {
    auditor: Arc<Auditor>,
    rules: Arc<Rules>,
    method: String,
    path: String,
    params: Vec<(String, String)>,
    headers: Vec<(String, String)>,
    remote: Option<String>,
    /// The body, once read for an event that shows it.
    body: OnceLock<Bytes>,
    subject: Option<Arc<Subject>>,
    /// Who acts as the user, when that is another.
    by: Option<String>,
    catalog: Option<Arc<Catalog>>,
}

impl Scope {
    /// Reads the body of `request` for events that show it, and gives the request back with the same body.
    pub async fn read_body(&self, request: Request) -> Request {
        if !self.rules.logs_body() || self.body.get().is_some() {
            return request;
        }
        let (parts, body) = request.into_parts();
        let bytes = to_bytes(body, usize::MAX).await.unwrap_or_default();
        let _ = self.body.set(bytes.clone());
        Request::from_parts(parts, Body::from(bytes))
    }

    /// The user, with the name of the one who signed in for it, and the catalog its indices resolve against.
    pub fn signed_in(&mut self, (subject, by): (Arc<Subject>, String), catalog: Arc<Catalog>) {
        self.by = (by != subject.user.name).then_some(by);
        self.subject = Some(subject);
        self.catalog = Some(catalog);
    }

    /// Whether an event for the signed-in user will want the body before the request runs: `AUTHENTICATED` or
    /// `GRANTED_PRIVILEGES` is on, or the body is checked item by item.
    #[must_use]
    pub fn wants_body_first(&self, action: &str, checks_items: bool) -> bool {
        let user = self.user();
        self.rules.logs_body()
            && (checks_items
                || self.rules.rest(Category::Authenticated, user, &self.path)
                || self.rules.transport(
                    Category::GrantedPrivileges,
                    user,
                    action,
                    request_type::of(action),
                ))
    }

    /// `FAILED_LOGIN` for `user`, the name the credentials gave (`<NONE>` without credentials).
    pub fn failed_login(&self, user: Option<&str>) {
        let user = user.unwrap_or(NO_USER);
        if !self.rules.rest(Category::FailedLogin, user, &self.path) {
            return;
        }
        let mut event = self.auditor.event(
            Category::FailedLogin,
            Some(Origin::Rest),
            Some(Origin::Rest),
        );
        event.0.add_rest_request(&self.request(), &self.rules);
        event.0.set("audit_request_effective_user", user);
        event.0.set("audit_request_effective_user_is_admin", false);
        self.auditor.record(event);
    }

    /// `AUTHENTICATED` for the signed-in user.
    pub fn authenticated(&self) {
        let user = self.user();
        if !self.rules.rest(Category::Authenticated, user, &self.path) {
            return;
        }
        let mut event = self.rest_event(Category::Authenticated);
        event.0.set("audit_request_effective_user_is_admin", false);
        if let Some(by) = &self.by {
            event.0.set("audit_request_initiating_user", by.as_str());
        }
        self.auditor.record(event);
    }

    /// A REST-layer privilege event of the security REST API: `MISSING_PRIVILEGES` with the refusal as its privilege,
    /// or `GRANTED_PRIVILEGES`.
    pub fn rest_privilege(&self, refusal: Option<&str>) {
        let category = if refusal.is_some() {
            Category::MissingPrivileges
        } else {
            Category::GrantedPrivileges
        };
        if !self.rules.rest(category, self.user(), &self.path) {
            return;
        }
        let mut event = self.rest_event(category);
        if let Some(refusal) = refusal {
            event.0.set("audit_request_privilege", refusal);
        }
        self.auditor.record(event);
    }

    /// The transport-layer event of `category` for `action` on the index `expressions`.
    pub fn privilege(&self, category: Category, action: &str, expressions: &[&str]) {
        let kind = request_type::of(action);
        if !self.rules.transport(category, self.user(), action, kind) {
            return;
        }
        let (mut event, millis) =
            self.auditor
                .event(category, Some(Origin::Rest), Some(Origin::Transport));
        event.add_transport_request(&self.request(), &self.rules);
        self.add_user(&mut event);
        event.add_privilege(action, kind);
        let named: Vec<String> = expressions
            .iter()
            .flat_map(|expression| expression.split(','))
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect();
        let mut resolved: Vec<String> = expressions
            .iter()
            .filter_map(|expression| {
                let catalog = self.catalog.as_ref()?;
                catalog.resolve(&catalog.known(expression)?).ok()
            })
            .flatten()
            .collect();
        resolved.sort();
        resolved.dedup();
        event.add_indices(&named, &resolved, &self.rules);
        self.auditor.record((event, millis));
    }

    /// `GRANTED_PRIVILEGES` for `action`, and `INDEX_EVENT` too when it is an `indices:admin/*` action.
    ///
    /// Without an `action` nothing is recorded: who reads the body tells of those that it needs.
    pub fn granted(&self, action: &str, expressions: &[&str]) {
        if action.is_empty() {
            return;
        }
        self.privilege(Category::GrantedPrivileges, action, expressions);
        if action.starts_with("indices:admin/") {
            self.privilege(Category::IndexEvent, action, expressions);
        }
    }

    fn user(&self) -> &str {
        self.subject
            .as_ref()
            .map_or(NO_USER, |subject| subject.user.name.as_str())
    }

    fn rest_event(&self, category: Category) -> (Event, i64) {
        let (mut event, millis) =
            self.auditor
                .event(category, Some(Origin::Rest), Some(Origin::Rest));
        event.add_rest_request(&self.request(), &self.rules);
        self.add_user(&mut event);
        (event, millis)
    }

    fn add_user(&self, event: &mut Event) {
        if let Some(subject) = &self.subject {
            event.add_user(&subject.user.name, subject.roles(), AUTH_METHOD);
        }
    }

    fn request(&self) -> event::Request<'_> {
        event::Request {
            method: &self.method,
            path: &self.path,
            params: self.params.clone(),
            headers: self.headers.clone(),
            remote: self.remote.clone(),
            body: self.body.get().map(|body| &body[..]),
        }
    }

    /// Runs `future` with this scope in reach of [`missing_privileges`].
    pub async fn run<F: Future>(self, future: F) -> F::Output {
        SCOPE.scope(Arc::new(self), future).await
    }
}

/// Records `MISSING_PRIVILEGES` for `action` on `expression` in the request that runs now, if it has a scope: a
/// refused item of a `_bulk`, `_mget` or `_msearch`, or another user's scroll.
pub fn missing_privileges(action: &str, expression: &str) {
    let expressions: &[&str] = if expression.is_empty() {
        &[]
    } else {
        &[expression]
    };
    missing_privileges_in(action, expressions);
}

/// `call` with the scope of the request that runs now, for a blocking thread that writes or reads for the request.
pub fn carried<T>(call: impl FnOnce() -> T) -> impl FnOnce() -> T {
    let scope = SCOPE.try_with(Arc::clone).ok();
    move || match scope {
        Some(scope) => SCOPE.sync_scope(scope, call),
        None => call(),
    }
}

/// [`carried`] for `work` that goes on in a task of its own.
pub fn carried_on<F: Future>(work: F) -> impl Future<Output = F::Output> {
    let scope = SCOPE.try_with(Arc::clone).ok();
    async move {
        match scope {
            Some(scope) => SCOPE.scope(scope, work).await,
            None => work.await,
        }
    }
}

/// Reads the body of a refused `request` for the event that records it, in the request that runs now.
pub async fn keep_body(request: Request) {
    let Ok(scope) = SCOPE.try_with(Arc::clone) else {
        return;
    };
    scope.read_body(request).await;
}

/// Records `MISSING_PRIVILEGES` for `action` on `expressions` in the request that runs now.
pub fn missing_privileges_in(action: &str, expressions: &[&str]) {
    let _ = SCOPE.try_with(|scope| {
        scope.privilege(Category::MissingPrivileges, action, expressions);
    });
}

/// Records `GRANTED_PRIVILEGES` (and `INDEX_EVENT`) for `action` on `expressions` in the request that runs now.
pub fn granted(action: &str, expressions: &[&str]) {
    let _ = SCOPE.try_with(|scope| scope.granted(action, expressions));
}

/// Records the security REST API's access check in the request that runs now: refused with `refusal`, or granted.
pub fn rest_privilege(refusal: Option<&str>) {
    let _ = SCOPE.try_with(|scope| scope.rest_privilege(refusal));
}

/// The headers of a request, by name, with values that are not text shown as far as they are.
fn headers(map: &HeaderMap) -> Vec<(String, String)> {
    map.iter()
        .map(|(name, value)| {
            (
                name.as_str().to_owned(),
                String::from_utf8_lossy(value.as_bytes()).into_owned(),
            )
        })
        .collect()
}

pub(crate) fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .unwrap_or_default()
}
