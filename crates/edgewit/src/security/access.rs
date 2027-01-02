//! Who may make which request of the security REST API (ADR 0515): users with a role of `security.restapi_roles_enabled`,
//! but for what `security.restapi_endpoints_disabled` switches off, and users with the `restapi:admin/…` permission of an
//! endpoint.

use axum::{http::Method, response::Response};
use edgewit_security::{Subject, privileges::REST_ADMIN, rest::Reply};
use serde_json::{Map, Value};

use super::{Layer, api::reply, audit};
use crate::config::{
    endpoints::{self, Disabled, ENDPOINTS, METHODS, Requests},
    security::Security,
};

/// The permission of an endpoint after `restapi:admin/`, and the method that somebody asks it with.
pub(super) type Asked<'a> = (&'a str, &'a Method);

pub struct Access {
    roles: Vec<String>,
    disabled: Disabled,
}

impl Access {
    #[must_use]
    pub fn new(settings: &Security) -> Self {
        Self {
            roles: settings.restapi_roles_enabled.clone(),
            disabled: settings.restapi_endpoints_disabled.clone(),
        }
    }

    /// Whether a role lets `subject` use the REST API.
    #[must_use]
    pub fn has_role(&self, subject: &Subject) -> bool {
        subject.roles().iter().any(|role| self.roles.contains(role))
    }

    /// The methods that are switched off for `subject`, by endpoint, as `permissionsinfo` shows them: all without a role
    /// for the REST API.
    #[must_use]
    pub fn shown(&self, subject: &Subject) -> Value {
        let requests = if self.has_role(subject) {
            self.disabled.of(subject.roles())
        } else {
            endpoints::all()
        };
        let mut shown = Map::new();
        for (endpoint, method) in requests {
            let methods = shown
                .entry(ENDPOINTS[endpoint])
                .or_insert_with(|| Value::Array(Vec::new()));
            if let Value::Array(methods) = methods {
                methods.push(METHODS[method].into());
            }
        }
        Value::Object(shown)
    }

    /// Why `subject` may not ask for it, if it may not.
    fn refusal(&self, subject: &Subject, (permission, method): Asked<'_>) -> Option<String> {
        let endpoint = endpoint(permission);
        let asked = endpoints::place(&ENDPOINTS, &endpoint)
            .zip(endpoints::place(&METHODS, method.as_str()));
        let is_in = |requests: &Requests| asked.is_some_and(|asked| requests.contains(&asked));
        let has_role = self.has_role(subject);
        let by_role = has_role && !is_in(&self.disabled.of(subject.roles()));
        let by_permission = || !is_in(self.disabled.of_everybody()) && may(subject, permission);
        if by_role || by_permission() {
            return None;
        }
        let why = if has_role {
            format!("any access to endpoint {endpoint} and method {method}")
        } else {
            "any role privileged for admin access".to_owned()
        };
        let roles: Vec<&str> = subject.roles().iter().map(String::as_str).collect();
        Some(format!(
            "No permission to access REST API: User {} with Security roles [{}] does not have {why}",
            subject.user.name,
            roles.join(", ")
        ))
    }
}

/// OpenSearch's name of the endpoint of `permission`.
fn endpoint(permission: &str) -> String {
    match permission.split('/').next().unwrap_or_default() {
        "tenancy" => "TENANTS".to_owned(),
        name => name.to_uppercase(),
    }
}

/// Whether `subject` has the `restapi:admin/…` permission of `endpoint`, which `*` does not include.
pub(super) fn may(subject: &Subject, endpoint: &str) -> bool {
    let action = format!("{REST_ADMIN}{endpoint}");
    subject.privileges.allows_cluster(&action)
}

/// Whether `subject` may ask for it.
pub(super) fn allows(layer: &Layer, subject: &Subject, asked: Asked<'_>) -> bool {
    layer.access.refusal(subject, asked).is_none()
}

/// The 403 when `subject` may not ask for it, recorded with the audit events of the REST layer (ADR 0076) as the plugin
/// records its access check.
pub(super) fn refuse_api(layer: &Layer, subject: &Subject, asked: Asked<'_>) -> Option<Response> {
    let refusal = layer.access.refusal(subject, asked);
    audit::rest_privilege(refusal.as_deref());
    refusal.map(|refusal| reply(&Reply::forbidden(&refusal)))
}

/// The 403 when `subject` may not ask an endpoint that needs a permission of its own: access to the REST API is not
/// enough.
pub(super) fn refuse_own(layer: &Layer, subject: &Subject, asked: Asked<'_>) -> Option<Response> {
    let denied = || (!may(subject, asked.0)).then(|| reply(&Reply::forbidden("Access denied")));
    refuse_api(layer, subject, asked).or_else(denied)
}
