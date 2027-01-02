//! One audit event, with the plugin's field names (`AuditMessage`, `audit_format_version` 4): what every event holds
//! (category, time, node, layer and origin), and what the REST request, the user and the privilege add.
//! <https://docs.opensearch.org/latest/security/audit-logs/field-reference/>

use serde_json::{Map, Value};

use super::{Category, Origin, Rules};

/// The plugin's message format.
const FORMAT_VERSION: u64 = 4;

/// What the plugin writes instead of a body that holds a password on the account and user endpoints.
const SENSITIVE: &str = "__SENSITIVE__";

/// The node that records events.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Node {
    pub id: String,
    pub name: String,
    pub host_address: String,
    pub host_name: String,
    pub cluster_name: String,
}

/// The parts of a REST request an event may show.
#[derive(Debug, Clone, Default)]
pub struct Request<'a> {
    pub method: &'a str,
    pub path: &'a str,
    /// URL parameters, decoded, in order.
    pub params: Vec<(String, String)>,
    /// Headers, by name as received.
    pub headers: Vec<(String, String)>,
    /// The client's IP address.
    pub remote: Option<String>,
    /// The body, when it was read.
    pub body: Option<&'a [u8]>,
}

/// An event, ready to be written.
#[derive(Debug, Clone, PartialEq)]
pub struct Event(Map<String, Value>);

impl Event {
    /// An event of `category` recorded on `layer` for a request from `origin`, at `timestamp` (the plugin's
    /// `yyyy-MM-dd'T'HH:mm:ss.SSSZZ` in UTC). Compliance events have no layer, and
    /// that of the node's own configuration has no origin either: no request caused it.
    #[must_use]
    pub fn new(
        category: Category,
        origin: Option<Origin>,
        layer: Option<Origin>,
        node: &Node,
        timestamp: String,
    ) -> Self {
        let mut event = Self(Map::new());
        event.set("audit_format_version", FORMAT_VERSION);
        event.set("audit_category", category.name());
        event.set("@timestamp", timestamp);
        event.set("audit_node_host_address", node.host_address.as_str());
        event.set("audit_node_id", node.id.as_str());
        event.set("audit_node_host_name", node.host_name.as_str());
        event.set("audit_node_name", node.name.as_str());
        event.set("audit_cluster_name", node.cluster_name.as_str());
        if let Some(origin) = origin {
            event.set("audit_request_origin", origin.name());
        }
        if let Some(layer) = layer {
            event.set("audit_request_layer", layer.name());
        }
        event
    }

    /// Sets `key`.
    pub fn set(&mut self, key: &str, value: impl Into<Value>) {
        self.0.insert(key.to_owned(), value.into());
    }

    /// The field `key`, if set.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key)
    }

    /// The category's name.
    #[must_use]
    pub fn category(&self) -> &str {
        self.0
            .get("audit_category")
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    /// The client address and the REST fields of `request` (`addRestRequestInfo`): path, headers and parameters the
    /// rules keep, method, user agent, and the body when `log_request_body` is on.
    pub fn add_rest_request(&mut self, request: &Request<'_>, rules: &Rules) {
        self.add_remote(request);
        self.set("audit_rest_request_path", request.path);
        let mut headers = Map::new();
        for (name, value) in request
            .headers
            .iter()
            .filter(|(name, _)| rules.keeps_header(name))
        {
            if let Value::Array(values) = headers
                .entry(name.clone())
                .or_insert_with(|| Value::Array(Vec::new()))
            {
                values.push(value.as_str().into());
            }
        }
        if !headers.is_empty() {
            self.set("audit_rest_request_headers", headers);
        }
        let params: Map<String, Value> = request
            .params
            .iter()
            .filter(|(name, _)| rules.keeps_param(name))
            .map(|(name, value)| (name.clone(), value.as_str().into()))
            .collect();
        if !params.is_empty() {
            self.set("audit_rest_request_params", params);
        }
        self.set("audit_rest_request_method", request.method);
        if let Some((_, agent)) = request
            .headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("user-agent") && rules.keeps_header(name))
            .filter(|(_, agent)| !agent.is_empty())
        {
            self.set("audit_request_user_agent", agent.as_str());
        }
        self.add_body(request, rules);
    }

    /// The client address and the body of `request`, as a transport-layer event of a REST request holds them.
    pub fn add_transport_request(&mut self, request: &Request<'_>, rules: &Rules) {
        self.add_remote(request);
        self.add_body(request, rules);
    }

    /// The effective user, its security roles (sorted) and how it signed in (`basic`).
    pub fn add_user<'a>(
        &mut self,
        name: &str,
        roles: impl IntoIterator<Item = &'a String>,
        method: &str,
    ) {
        self.set("audit_request_effective_user", name);
        let mut roles: Vec<&String> = roles.into_iter().collect();
        roles.sort();
        roles.dedup();
        if !roles.is_empty() {
            self.set(
                "audit_request_user_roles",
                roles
                    .into_iter()
                    .map(|role| Value::from(role.as_str()))
                    .collect::<Vec<_>>(),
            );
        }
        if !method.is_empty() {
            self.set("audit_request_auth_method", method);
        }
    }

    /// The privilege a transport-layer event is about, and the request type that runs it.
    pub fn add_privilege(&mut self, privilege: &str, request_type: Option<&str>) {
        self.set("audit_request_privilege", privilege);
        if let Some(kind) = request_type {
            self.set("audit_transport_request_type", kind);
        }
    }

    /// The indices a request names and the indices they resolve to, when the rules resolve indices.
    pub fn add_indices(&mut self, named: &[String], resolved: &[String], rules: &Rules) {
        if !rules.resolves_indices() || named.is_empty() {
            return;
        }
        let list = |names: &[String]| {
            names
                .iter()
                .map(|name| Value::from(name.as_str()))
                .collect::<Vec<_>>()
        };
        self.set("audit_trace_indices", list(named));
        if !resolved.is_empty() {
            self.set("audit_trace_resolved_indices", list(resolved));
        }
    }

    /// Shows `body` in place of the body of the whole request.
    pub fn set_body(&mut self, body: Option<String>) {
        self.0.remove("audit_request_body");
        if let Some(body) = body {
            self.set("audit_request_body", body);
        }
    }

    /// The event as a JSON object.
    #[must_use]
    pub fn into_value(self) -> Value {
        Value::Object(self.0)
    }

    fn add_remote(&mut self, request: &Request<'_>) {
        if let Some(remote) = &request.remote {
            self.set("audit_request_remote_address", remote.as_str());
        }
    }

    fn add_body(&mut self, request: &Request<'_>, rules: &Rules) {
        if !rules.logs_body() {
            return;
        }
        let Some(body) = request.body.filter(|body| !body.is_empty()) else {
            return;
        };
        self.set("audit_request_body", body_text(request.path, body));
    }
}

/// A body as the plugin shows it: JSON compacted, other text as it is, and `__SENSITIVE__` for a body with a password
/// on the account and internal users endpoints. The login of a remote reindex, which the plugin shows, is hidden too.
#[must_use]
pub fn body_text(path: &str, body: &[u8]) -> String {
    let text = serde_json::from_slice::<Value>(body).map_or_else(
        |_| match String::from_utf8_lossy(body) {
            text if path == "/_reindex" && text.contains("password") => SENSITIVE.to_owned(),
            text => text.into_owned(),
        },
        |mut json| {
            hide_login(&mut json);
            json.to_string()
        },
    );
    if is_sensitive_path(path) && text.contains("password") {
        return SENSITIVE.to_owned();
    }
    text
}

/// Hides how a remote reindex signs in: its password, and its headers, which can hold a token.
fn hide_login(body: &mut Value) {
    let Some(remote) = body.pointer_mut("/source/remote") else {
        return;
    };
    for field in ["password", "headers"] {
        if let Some(value) = remote.get_mut(field) {
            *value = SENSITIVE.into();
        }
    }
}

/// `/(_opendistro/_security|_plugins/_security)/api/(account.*|internalusers.*|user.*)`.
fn is_sensitive_path(path: &str) -> bool {
    ["/_opendistro/_security/api/", "/_plugins/_security/api/"]
        .iter()
        .filter_map(|prefix| path.strip_prefix(prefix))
        .any(|rest| {
            ["account", "internalusers", "user"]
                .iter()
                .any(|start| rest.starts_with(start))
        })
}

#[cfg(test)]
mod tests;
