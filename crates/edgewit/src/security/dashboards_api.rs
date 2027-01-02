//! The security plugin's endpoints for OpenSearch Dashboards (ADR 0091): `dashboardsinfo`, which Dashboards reads at
//! sign-in for its multitenancy settings, and `api/tenancy/config`, which shows them. They come from
//! `security.dashboards.*` until `PUT api/tenancy/config` changes them (ADR 0421).

use std::sync::Arc;

use axum::{extract::Request, http::Method, response::Response};
use edgewit_security::{
    Subject,
    authc::OnForbidden,
    rest::{self, Reply},
    tenancy::{Dashboards, changes::Changes},
};
use serde_json::{Value, json};

use super::{
    Layer, access::refuse_api, api, audit::compliance::internal_config_written, in_force::InForce,
    store::TENANCY_FILE,
};
use crate::error;

/// `security.dashboards.*`, and what the REST API changed of them.
pub struct Settings {
    configured: Dashboards,
    changed: InForce<(Changes, Arc<Dashboards>)>,
}

impl Settings {
    pub(super) fn new(configured: Dashboards) -> Self {
        let changed = InForce::new((Changes::default(), Arc::new(configured.clone())));
        Self {
            configured,
            changed,
        }
    }

    /// The settings in force.
    pub(super) fn get(&self) -> Arc<Dashboards> {
        Arc::clone(&self.changed.get().1)
    }

    /// The settings with `changes` instead of those in force.
    fn with(&self, changes: &Changes) -> Dashboards {
        changes.over(&self.configured)
    }

    fn in_force(&self) -> (Changes, Arc<Dashboards>) {
        (*self.changed.get()).clone()
    }

    pub(super) fn replace(&self, changes: Changes) {
        let settings = Arc::new(self.with(&changes));
        self.changed.replace((changes, settings));
    }
}

/// OpenSearch's password rule as `dashboardsinfo` describes it when no other is set.
const PASSWORD_MESSAGE: &str = "Password should be at least 8 characters long and contain at least one uppercase \
                                letter, one lowercase letter, one digit, and one special character.";

/// The regular expression of [`PASSWORD_MESSAGE`].
const PASSWORD_REGEX: &str = r"(?=.*[A-Z])(?=.*[^a-zA-Z\d])(?=.*[0-9])(?=.*[a-z]).{8,}";

/// `GET|POST /_plugins/_security/dashboardsinfo`.
#[must_use]
pub fn info(layer: &Layer, subject: &Subject) -> Response {
    let dashboards = layer.dashboards.get();
    let tokens = layer.tokens.settings();
    api::reply(&Reply {
        status: 200,
        body: json!({
            "user_name": subject.user.name,
            "not_fail_on_forbidden_enabled": layer.methods().authc.on_forbidden != OnForbidden::Refuse,
            "opensearch_dashboards_mt_enabled": dashboards.multitenancy_enabled,
            "opensearch_dashboards_index": dashboards.index,
            "opensearch_dashboards_server_user": dashboards.server_username,
            "multitenancy_enabled": dashboards.multitenancy_enabled,
            "preferred_tenants": dashboards.preferred_tenants,
            "private_tenant_enabled": dashboards.private_tenant_enabled,
            "default_tenant": dashboards.default_tenant,
            "sign_in_options": dashboards.sign_in_options,
            "password_validation_error_message": PASSWORD_MESSAGE,
            "password_validation_regex": PASSWORD_REGEX,
            "resource_sharing_enabled": false,
            "api_tokens_enabled": tokens.enabled,
            "max_duration_seconds": tokens.max_duration_seconds,
        }),
    })
}

/// Answers `/api/tenancy/config`, for callers with REST API access or `restapi:admin/tenancy`.
pub(super) async fn config(layer: &Layer, subject: &Subject, request: Request) -> Response {
    let method = request.method();
    if !matches!(*method, Method::GET | Method::PUT) {
        return error::method_not_allowed(&[Method::PUT, Method::GET], method, request.uri());
    }
    if let Some(refused) = refuse_api(layer, subject, ("tenancy", method)) {
        return refused;
    }
    if *method == Method::GET {
        return api::reply(&rest::tenancy::get(&layer.dashboards.get()));
    }
    let body = match api::json_body(request).await {
        Ok(body) => body,
        Err(refused) => return refused,
    };
    if !layer.store.is_writable() {
        return api::reply(&Reply::forbidden(
            "security.source is \"files\": change security.dashboards.* in Edgewit's configuration and restart",
        ));
    }
    let _one_at_a_time = layer.writes.lock().await;
    change(layer, &body).await.unwrap_or_else(|refused| refused)
}

/// Applies the changes of `body`, once they are saved.
async fn change(layer: &Layer, body: &Value) -> Result<Response, Response> {
    let refused = |refused: Reply| api::reply(&refused);
    let known = rest::tenancy::Known {
        config: &layer.security.config(),
        sign_in: &layer.methods().authc.shown,
    };
    let asked = rest::tenancy::put(body, known).map_err(refused)?;
    let (changes, before) = layer.dashboards.in_force();
    let changes = asked.or(&changes);
    let after = layer.dashboards.with(&changes);
    rest::tenancy::check(&after, known).map_err(refused)?;
    layer.save(TENANCY_FILE, &changes).await?;
    let (before, after) = (rest::tenancy::get(&before), rest::tenancy::get(&after));
    let document =
        |settings: &Value| json!({"config": {"config": {"dynamic": {"kibana": settings}}}});
    internal_config_written(&document(&before.body), &document(&after.body));
    layer.dashboards.replace(changes);
    Ok(api::reply(&after))
}

#[cfg(test)]
mod tests;
