//! `/_plugins/_security/api/audit` (ADR 0076): `GET` shows the audit configuration, `PUT …/audit/config` replaces it
//! and `PATCH` changes it, for callers with REST API access or `restapi:admin/audit`. The rules are
//! `edgewit_security::rest::audit`'s; a change is saved (with `security.source = "api"`) and put in force at once.

use std::sync::Arc;

use axum::{
    extract::Request,
    http::Method,
    response::{IntoResponse, Response},
};
use edgewit_security::{Subject, rest, rest::Reply};

use super::{
    Layer,
    api::{json_body, refuse_api, reply},
};
use crate::error;

/// Answers `/api/audit` (`config`: `/api/audit/config`).
pub async fn handle(
    layer: &Arc<Layer>,
    subject: &Subject,
    config: bool,
    request: Request,
) -> Response {
    let method = request.method().clone();
    let known = matches!(
        (&method, config),
        (
            &Method::GET | &Method::PATCH | &Method::POST | &Method::DELETE,
            false
        ) | (&Method::PUT, true)
    );
    if !known {
        return error::no_handler_sync(&method, request.uri()).into_response();
    }
    if let Some(refused) = refuse_api(layer, subject, "audit") {
        return refused;
    }
    let current = layer.auditor.rules().config().clone();
    match method {
        Method::GET => reply(&rest::audit::get(&current)),
        Method::PUT => change(layer, request, |_, body| rest::audit::put(body)).await,
        Method::PATCH => change(layer, request, rest::audit::patch).await,
        method => reply(&Reply::message(
            501,
            &format!("Method {method} not supported for this action."),
        )),
    }
}

/// Applies `operation` to the audit configuration in force and the JSON body, then saves and applies the result. Changes
/// run one at a time, with the other changes of the security configuration.
async fn change<F>(layer: &Arc<Layer>, request: Request, operation: F) -> Response
where
    F: FnOnce(&edgewit_security::audit::AuditConfig, &serde_json::Value) -> rest::audit::Changed,
{
    let body = match json_body(request).await {
        Ok(body) => body,
        Err(refused) => return refused,
    };
    if !layer.store.is_writable() {
        return reply(&Reply::forbidden(
            "security.source is \"files\": change audit.yml in security.config_dir and restart",
        ));
    }
    let _one_at_a_time = layer.writes.lock().await;
    let current = layer.auditor.rules().config().clone();
    let (config, answer) = match operation(&current, &body) {
        Ok(changed) => changed,
        Err(refused) => return reply(&refused),
    };
    let saved = match serde_json::to_vec_pretty(&config) {
        Ok(bytes) => {
            let (_, file) = super::store::Store::FILES;
            let store = &layer.store;
            layer
                .persist(file, bytes, |bytes| store.write(file, bytes))
                .await
        }
        Err(err) => Err(err.into()),
    };
    if let Err(err) = saved {
        tracing::error!("cannot save the audit configuration: {err}");
        return reply(&Reply::internal(&format!("Error {err}")));
    }
    let document = |config: &edgewit_security::audit::AuditConfig| serde_json::json!({ "audit": { "config": config } });
    super::audit::compliance::internal_config_written(&document(&current), &document(&config));
    layer.auditor.replace(config);
    reply(&answer)
}
