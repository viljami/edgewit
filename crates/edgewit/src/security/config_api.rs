//! `/_plugins/_security/api/securityconfig` (ADR 0364): how users sign in, which the "Authentication" page of OpenSearch
//! Dashboards shows. It comes from `config.yml` until somebody with `restapi:admin/config/update` changes it (ADR 0422),
//! as in OpenSearch with `plugins.security.restapi.admin.enabled`.

use axum::{
    extract::Request,
    http::Method,
    response::{IntoResponse, Response},
};
use edgewit_security::{
    Subject,
    rest::{self, Reply, securityconfig::Current},
};
use serde_json::{Value, json};

use super::{
    Layer,
    api::{json_body, may, refuse_api, reply},
    audit::compliance::internal_config_written,
    methods::Methods,
    store::SIGN_IN_FILE,
};
use crate::error;

/// The permission to change it: `restapi:admin/config/update`.
const UPDATE: &str = "config/update";

/// Answers `/api/securityconfig` (`config`: `/api/securityconfig/config`).
pub(super) async fn handle(
    layer: &Layer,
    subject: &Subject,
    config: bool,
    request: Request,
) -> Response {
    let method = request.method();
    let operation = match (method, config) {
        (&Method::GET, false) => None,
        (&Method::PATCH, false) => {
            Some(rest::securityconfig::patch as fn(Current<'_>, &Value) -> _)
        }
        (&Method::PUT, true) => Some(rest::securityconfig::put as fn(Current<'_>, &Value) -> _),
        _ => return error::no_handler_sync(method, request.uri()).into_response(),
    };
    let may_update = may(subject, UPDATE);
    if let Some(refused) = (!may_update)
        .then(|| refuse_api(layer, subject, "config"))
        .flatten()
    {
        return refused;
    }
    let Some(operation) = operation else {
        return reply(&rest::securityconfig::get(&shown(layer, &layer.methods())));
    };
    if !may_update {
        return reply(&Reply::forbidden("Access denied"));
    }
    let body = match json_body(request).await {
        Ok(body) => body,
        Err(refused) => return refused,
    };
    if !layer.store.is_writable() {
        return reply(&Reply::forbidden(
            "security.source is \"files\": change config.yml in security.config_dir and restart",
        ));
    }
    let _one_at_a_time = layer.writes.lock().await;
    let changed = change(layer, operation, &body).await;
    changed.unwrap_or_else(|refused| refused)
}

/// Has users sign in as `operation` makes of `body`, once that works on this node and is saved.
async fn change(
    layer: &Layer,
    operation: fn(Current<'_>, &Value) -> rest::securityconfig::Changed,
    body: &Value,
) -> Result<Response, Response> {
    let before = layer.methods();
    let before_shown = shown(layer, &before);
    let current = Current {
        shown: &before_shown,
        given: &before.authc.given,
    };
    let (dynamic, answer) = operation(current, body).map_err(|refused| reply(&refused))?;
    let methods = Methods::stored(dynamic.clone(), &layer.place).map_err(|why| {
        let why = why.strip_prefix("config.yml: ").unwrap_or(&why);
        reply(&Reply::error(why))
    })?;
    layer.save(SIGN_IN_FILE, &dynamic).await?;
    let document = |dynamic: &Value| json!({"config": {"config": {"dynamic": dynamic}}});
    internal_config_written(&document(&before_shown), &document(&shown(layer, &methods)));
    layer.methods.replace(methods);
    // Whoever signed in did so in a way that may be gone.
    layer.forget();
    Ok(reply(&answer))
}

/// `config.dynamic` with `methods`, and what Edgewit's own settings say of the other sections.
fn shown(layer: &Layer, methods: &Methods) -> Value {
    let mut dynamic = methods.authc.shown.clone();
    let dashboards = layer.dashboards.get();
    let tokens = layer.tokens.settings();
    dynamic["kibana"] = json!({
        "multitenancy_enabled": dashboards.multitenancy_enabled,
        "private_tenant_enabled": dashboards.private_tenant_enabled,
        "default_tenant": dashboards.default_tenant,
        "server_username": dashboards.server_username,
        "index": dashboards.index,
        "sign_in_options": dashboards.sign_in_options,
        "preferred_tenants": dashboards.preferred_tenants,
    });
    dynamic["api_tokens"] = json!({
        "enabled": tokens.enabled,
        "max_tokens": tokens.max_tokens,
        "max_duration_seconds": tokens.max_duration_seconds,
    });
    dynamic
}

#[cfg(test)]
mod tests;
