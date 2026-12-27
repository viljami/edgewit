//! `/_plugins/_security/api/securityconfig` (ADR 0364): how users sign in, which the "Authentication" page of OpenSearch
//! Dashboards shows. It comes from `config.yml` and cannot be changed through the REST API, as in OpenSearch unless
//! `plugins.security.unsupported.restapi.allow_securityconfig_modification` is set.

use axum::{
    extract::Request,
    http::Method,
    response::{IntoResponse, Response},
};
use edgewit_security::{Subject, rest::Reply};
use serde_json::json;

use super::{
    Layer,
    api::{refuse_api, reply},
};
use crate::error;

/// Answers `/api/securityconfig` (`config`: `/api/securityconfig/config`).
pub fn handle(layer: &Layer, subject: &Subject, config: bool, request: &Request) -> Response {
    let method = request.method();
    if !matches!(
        (method, config),
        (&Method::GET | &Method::PATCH, false) | (&Method::PUT, true)
    ) {
        return error::no_handler_sync(method, request.uri()).into_response();
    }
    if let Some(refused) = refuse_api(layer, subject, "config") {
        return refused;
    }
    if *method != Method::GET {
        return reply(&Reply::forbidden("Access denied"));
    }
    let mut dynamic = layer.authc.shown.clone();
    let dashboards = &layer.dashboards;
    let tokens = layer.tokens.settings();
    dynamic["kibana"] = json!({
        "multitenancy_enabled": dashboards.multitenancy_enabled,
        "private_tenant_enabled": dashboards.private_tenant_enabled,
        "default_tenant": dashboards.default_tenant,
        "server_username": dashboards.server_username,
        "index": dashboards.index,
        "preferred_tenants": [],
    });
    dynamic["api_tokens"] = json!({
        "enabled": tokens.enabled,
        "max_tokens": tokens.max_tokens,
        "max_duration_seconds": tokens.max_duration_seconds,
    });
    reply(&Reply {
        status: 200,
        body: json!({"config": {"dynamic": dynamic}}),
    })
}
