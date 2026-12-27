//! The security plugin's endpoints for OpenSearch Dashboards (ADR 0091): `dashboardsinfo`, which Dashboards reads at
//! sign-in for its multitenancy settings, and `api/tenancy/config`, which shows them. The settings come from
//! `security.dashboards.*`, so `PUT api/tenancy/config` is refused rather than changing nothing.

use axum::{http::Method, response::Response};
use edgewit_security::{Subject, authc::OnForbidden, rest::Reply};
use serde_json::json;

use super::{Layer, api};

/// OpenSearch's password rule as `dashboardsinfo` describes it when no other is set.
const PASSWORD_MESSAGE: &str = "Password should be at least 8 characters long and contain at least one uppercase \
                                letter, one lowercase letter, one digit, and one special character.";

/// The regular expression of [`PASSWORD_MESSAGE`].
const PASSWORD_REGEX: &str = r"(?=.*[A-Z])(?=.*[^a-zA-Z\d])(?=.*[0-9])(?=.*[a-z]).{8,}";

/// `GET|POST /_plugins/_security/dashboardsinfo`.
#[must_use]
pub fn info(layer: &Layer, subject: &Subject) -> Response {
    let dashboards = &layer.dashboards;
    let tokens = layer.tokens.settings();
    api::reply(&Reply {
        status: 200,
        body: json!({
            "user_name": subject.user.name,
            "not_fail_on_forbidden_enabled": layer.authc.on_forbidden != OnForbidden::Refuse,
            "opensearch_dashboards_mt_enabled": dashboards.multitenancy_enabled,
            "opensearch_dashboards_index": dashboards.index,
            "opensearch_dashboards_server_user": dashboards.server_username,
            "multitenancy_enabled": dashboards.multitenancy_enabled,
            "preferred_tenants": [],
            "private_tenant_enabled": dashboards.private_tenant_enabled,
            "default_tenant": dashboards.default_tenant,
            "sign_in_options": [],
            "password_validation_error_message": PASSWORD_MESSAGE,
            "password_validation_regex": PASSWORD_REGEX,
            "resource_sharing_enabled": false,
            "api_tokens_enabled": tokens.enabled,
            "max_duration_seconds": tokens.max_duration_seconds,
        }),
    })
}

/// `GET|PUT /_plugins/_security/api/tenancy/config`, for callers with REST API access or `restapi:admin/tenancy`.
#[must_use]
pub fn config(layer: &Layer, subject: &Subject, method: &Method) -> Response {
    if let Some(refused) = api::refuse_api(layer, subject, "tenancy") {
        return refused;
    }
    let dashboards = &layer.dashboards;
    match *method {
        Method::GET => api::reply(&Reply {
            status: 200,
            body: json!({
                "default_tenant": dashboards.default_tenant,
                "private_tenant_enabled": dashboards.private_tenant_enabled,
                "multitenancy_enabled": dashboards.multitenancy_enabled,
                "sign_in_options": [],
                "preferred_tenants": [],
            }),
        }),
        Method::PUT => api::reply(&Reply::error(
            "The multitenancy settings come from security.dashboards.* in Edgewit's configuration; change them there.",
        )),
        ref method => api::reply(&Reply::message(
            501,
            &format!("Method {method} not supported for this action."),
        )),
    }
}
