//! The security plugin's REST endpoints under `/_plugins/_security/` (and the legacy `/_opendistro/_security/`):
//! `health`, `authinfo`, `whoami`, `sslinfo`, `tenantinfo`, `dashboardsinfo`, `api/account`, `api/permissionsinfo`, `api/tenancy/config`,
//! `api/securityconfig`, `api/cache`, `api/allowlist`, and
//! `api/{internalusers,roles,rolesmapping,actiongroups,tenants}` with GET, PUT, DELETE and PATCH. The rules are `edgewit_security::rest`'s; this module reads bodies, checks REST API
//! access, and saves and applies changes one at a time.

use std::{net::SocketAddr, sync::Arc};

use axum::{
    body::to_bytes,
    extract::Request,
    http::{Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};
use edgewit_security::{
    Kind, SecurityConfig, Subject, apitoken, certificate::Certificate, onbehalf,
    privileges::REST_ADMIN, rest, rest::Reply, validate,
};
use serde_json::{Value, json};

use super::{Layer, audit, audit_api, certificates_api, connection_api, store, tokens};
use crate::{error, params, render};

/// `GET|POST /_plugins/_security/health`: open to everyone, as OpenSearch's.
#[must_use]
pub fn health(method: &Method) -> Response {
    if !matches!(*method, Method::GET | Method::POST) {
        return reply(&Reply::message(
            501,
            &format!("Method {method} not supported for this action."),
        ));
    }
    reply(&Reply {
        status: 200,
        body: json!({
            "message": null,
            "mode": "strict",
            "status": "UP",
            "settings": {"plugins.security.cache.ttl_minutes": 60},
        }),
    })
}

/// The answer to `POST /_plugins/_security/api/authtoken`: the token that signs the user in from now on (ADR 0193).
#[must_use]
pub fn token(token: &str) -> Response {
    reply(&Reply {
        status: 200,
        body: json!({"authorization": format!("bearer {token}")}),
    })
}

/// Answers a security endpoint for an authenticated `subject`.
pub async fn handle(
    layer: &Arc<Layer>,
    subject: &Arc<Subject>,
    peer: Option<SocketAddr>,
    rest: &[String],
    (request, next): (Request, Next),
) -> Response {
    let method = request.method().clone();
    let parts: Vec<&str> = rest.iter().map(String::as_str).collect();
    if apitoken::is_token(&subject.user) && parts.as_slice() != ["authinfo"] {
        let message = format!("No permission to access REST API: {}", apitoken::DENIED);
        audit::rest_privilege(Some(&message));
        return reply(&Reply::forbidden(&message));
    }
    let headers = request.headers();
    let tenant = edgewit_security::tenants::requested(|name| {
        headers.get(name).and_then(|value| value.to_str().ok())
    })
    .map(str::to_owned);
    match (parts.as_slice(), &method) {
        (["authinfo"], &Method::GET | &Method::POST) => {
            let sign_out = layer.methods().sign_out_address(subject).await;
            let config = layer.security.config();
            authinfo(
                &config,
                subject,
                peer,
                request
                    .extensions()
                    .get::<Arc<Certificate>>()
                    .map(Arc::as_ref),
                tenant.as_deref(),
                sign_out.as_deref(),
            )
        }
        (["dashboardsinfo"], &Method::GET | &Method::POST) => {
            super::dashboards_api::info(layer, subject)
        }
        (["whoamiprotected"], &Method::GET) => {
            connection_api::who_am_i_protected(subject, &request)
        }
        (["sslinfo"], &Method::GET) if connection_api::is_legacy(request.uri()) => {
            connection_api::ssl_info(layer, &request)
        }
        (["tenantinfo"], &Method::GET | &Method::POST) => {
            connection_api::tenant_info(layer, subject)
        }
        (["api", "certificates" | "ssl", ..], _) => {
            certificates_api::handle(layer, subject, &parts[1..], (request, next)).await
        }
        (["api", "tenancy", "config"], _) => {
            super::dashboards_api::config(layer, subject, request).await
        }
        // It would outlive the ten minutes of the token.
        (["api", "apitokens"], &Method::POST) if super::issue::by_token(&request) => {
            reply(&Reply::forbidden(onbehalf::NO_TOKENS))
        }
        (["api", "apitokens"], _) => tokens::handle(layer, subject, None, request).await,
        (["api", "apitokens", id], _) => {
            let id = (*id).to_owned();
            tokens::handle(layer, subject, Some(&id), request).await
        }
        // Whoever is signed in needs no token, and gets none.
        (["api", "authtoken"], &Method::POST) => reply(&Reply::message(200, "")),
        (["api", "account"], &Method::GET) => reply(&rest::account::get(
            &layer.security.config(),
            subject,
            tenant.as_deref(),
        )),
        (["api", "generateonbehalfoftoken"], _) => {
            super::issue::handle(layer, subject, request).await
        }
        (["api", "account"], &Method::PUT) if super::issue::by_token(&request) => {
            reply(&Reply::forbidden(onbehalf::NO_PASSWORDS))
        }
        (["api", "account"], &Method::PUT) => {
            let (subject, policy) = (Arc::clone(subject), layer.security.policy());
            change(layer, request, move |config, body| {
                rest::account::change_password(config, &subject, body, policy)
            })
            .await
        }
        (["api", "permissionsinfo"], &Method::GET) => reply(&Reply {
            status: 200,
            body: json!({
                "user": subject.user.to_string(),
                "user_name": subject.user.name,
                "has_api_access": has_api_access(layer, subject, None),
                "disabled_endpoints": {},
            }),
        }),
        _ => manage(layer, subject, &parts, request).await,
    }
}

/// Answers the endpoint `parts` with which administrators change who may do what.
async fn manage(
    layer: &Arc<Layer>,
    subject: &Arc<Subject>,
    parts: &[&str],
    request: Request,
) -> Response {
    let method = request.method().clone();
    match (parts, &method) {
        (["api", "_upgrade_check"], &Method::GET) => upgrade(layer, subject, true),
        (["api", "_upgrade_perform"], &Method::POST) => upgrade(layer, subject, false),
        (["api", "internalusers", name, "authtoken"], &Method::POST) => {
            service_token(layer, subject, name).await
        }
        // An older name for the same users.
        (["api", "user"], &Method::GET)
        | (["api", "user", _], &Method::GET | &Method::PUT | &Method::DELETE) => {
            let name = parts.get(2).map(|name| (*name).to_owned());
            resource(layer, subject, Kind::InternalUsers, name, request).await
        }
        (["api", "user", _, "authtoken"], &Method::POST) => reply(&Reply::message(
            501,
            "Method POST not supported for this action.",
        )),
        (["api", "audit"] | ["api", "audit", "config"], _) => {
            audit_api::handle(layer, subject, parts.len() == 3, request).await
        }
        (["api", "securityconfig"] | ["api", "securityconfig", "config"], _) => {
            super::config_api::handle(layer, subject, parts.len() == 3, request).await
        }
        (["api", "allowlist"], _) => super::allowlist_api::handle(layer, subject, request).await,
        (["api", "nodesdn"], _) => super::nodes_dn_api::handle(layer, subject, None, request).await,
        (["api", "nodesdn", name], _) => {
            super::nodes_dn_api::handle(layer, subject, Some(name), request).await
        }
        (["api", "cache"], &Method::DELETE) => super::cache_api::flush(layer, subject, None).await,
        (["api", "cache", "user", name], &Method::DELETE) => {
            super::cache_api::flush(layer, subject, Some(name)).await
        }
        (["api", "cache"], &Method::GET | &Method::POST | &Method::PUT)
        | (["api", "migrate"], &Method::POST)
        | (["api", "validate"], &Method::GET) => {
            super::older_api::answer(layer, subject, parts[1], &request)
        }
        (["api", kind] | ["api", kind, _], _) if Kind::from_segment(kind).is_some() => {
            let kind = Kind::from_segment(kind).unwrap_or(Kind::Roles);
            let name = parts.get(2).map(|name| (*name).to_owned());
            resource(layer, subject, kind, name, request).await
        }
        _ => match methods(parts) {
            [] => error::no_handler_sync(&method, request.uri()).into_response(),
            allowed => error::method_not_allowed(allowed, &method, request.uri()),
        },
    }
}

/// The methods of the endpoint `parts`, where another one is refused by their names.
fn methods(parts: &[&str]) -> &'static [Method] {
    match parts {
        ["whoamiprotected"] | ["api", "_upgrade_check" | "user" | "validate"] => &[Method::GET],
        ["tenantinfo"] => &[Method::GET, Method::POST],
        ["api", "_upgrade_perform" | "migrate"] | ["api", "internalusers", _, "authtoken"] => {
            &[Method::POST]
        }
        ["api", "cache"] => &[Method::DELETE, Method::GET, Method::POST, Method::PUT],
        ["api", "user", _] => &[Method::DELETE, Method::PUT, Method::GET],
        _ => &[],
    }
}

/// `/api/<kind>[/<name>]`, for callers with REST API access.
async fn resource(
    layer: &Arc<Layer>,
    subject: &Arc<Subject>,
    kind: Kind,
    name: Option<String>,
    request: Request,
) -> Response {
    if let Some(refused) = refuse_api(layer, subject, kind.meta_type()) {
        return refused;
    }
    let caller = caller(subject, kind.meta_type());
    let policy = layer.security.policy();
    match request.method().clone() {
        Method::GET => {
            let config = layer.security.config();
            let mut found = rest::get(&config, kind, name.as_deref(), caller);
            let query = params::pairs(request.uri());
            if kind == Kind::InternalUsers
                && found.status == 200
                && let Some(filter_by) = params::last(&query, "filterBy")
            {
                rest::service::filter(&mut found.body, filter_by);
            }
            reply(&found)
        }
        Method::PUT => {
            change(layer, request, move |config, body| {
                rest::put(config, kind, name.as_deref(), body, caller, policy)
            })
            .await
        }
        Method::PATCH => {
            change(layer, request, move |config, body| {
                rest::patch(config, kind, name.as_deref(), body, caller, policy)
            })
            .await
        }
        Method::DELETE => {
            change(layer, request, move |config, _| {
                rest::delete(config, kind, name.as_deref(), caller)
            })
            .await
        }
        method => reply(&Reply::message(
            501,
            &format!("Method {method} not supported for this action."),
        )),
    }
}

/// `POST /api/internalusers/<name>/authtoken`: a new password for a service account.
async fn service_token(layer: &Arc<Layer>, subject: &Subject, name: &str) -> Response {
    let kind = Kind::InternalUsers.meta_type();
    if let Some(refused) = refuse_api(layer, subject, kind) {
        return refused;
    }
    let caller = caller(subject, kind);
    let name = name.to_owned();
    apply(layer, Value::Null, move |config, _| {
        rest::service::token(config, &name, caller)
    })
    .await
}

/// What `subject` may do with the configuration of the kind `kind`.
fn caller(subject: &Subject, kind: &str) -> rest::Caller {
    rest::Caller {
        admin: may(subject, kind),
    }
}

/// `_upgrade_check` and `_upgrade_perform`: whether the built-in roles changed since they were stored. They come with each
/// version here, so there is never anything to upgrade.
fn upgrade(layer: &Layer, subject: &Subject, is_check: bool) -> Response {
    if let Some(refused) = refuse_api(layer, subject, "rolesmapping") {
        return refused;
    }
    reply(&if is_check {
        Reply {
            status: 200,
            body: json!({"status": "OK", "upgradeAvailable": false}),
        }
    } else {
        Reply::bad_request("Unable to upgrade, no differences found in 'roles' config")
    })
}

/// Whether `subject` may use the REST API: a role in `security.restapi_roles_enabled`, or the `endpoint`'s
/// `restapi:admin/…` permission.
pub(super) fn has_api_access(layer: &Layer, subject: &Subject, endpoint: Option<&str>) -> bool {
    subject
        .roles()
        .iter()
        .any(|role| layer.restapi_roles.contains(role))
        || endpoint.is_some_and(|endpoint| may(subject, endpoint))
}

/// Whether `subject` has the `restapi:admin/…` permission of `endpoint`, which `*` does not include.
pub(super) fn may(subject: &Subject, endpoint: &str) -> bool {
    let action = format!("{REST_ADMIN}{endpoint}");
    subject.privileges.allows_cluster(&action)
}

/// The 403 when `subject` may not use an `endpoint` that needs a permission of its own: access to the REST API is not
/// enough.
pub(super) fn refuse_own(layer: &Layer, subject: &Subject, endpoint: &str) -> Option<Response> {
    refuse_api(layer, subject, endpoint)
        .or_else(|| (!may(subject, endpoint)).then(|| reply(&Reply::forbidden("Access denied"))))
}

/// The 403 when `subject` may not use the REST API's `endpoint`, recorded with the audit events of the REST layer
/// (ADR 0076) as the plugin records its access check.
pub(super) fn refuse_api(layer: &Layer, subject: &Subject, endpoint: &str) -> Option<Response> {
    if has_api_access(layer, subject, Some(endpoint)) {
        audit::rest_privilege(None);
        return None;
    }
    let roles: Vec<&str> = subject.roles().iter().map(String::as_str).collect();
    let message = format!(
        "No permission to access REST API: User {} with Security roles [{}] does not have any role privileged for admin access",
        subject.user.name,
        roles.join(", ")
    );
    audit::rest_privilege(Some(&message));
    Some(reply(&Reply::forbidden(&message)))
}

/// The JSON body of a change, or the plugin's 400. An empty body is `null` for a DELETE.
pub(super) async fn json_body(request: Request) -> Result<Value, Response> {
    let method = request.method().clone();
    let Ok(body) = to_bytes(request.into_body(), usize::MAX).await else {
        return Err(reply(&Reply::error("Could not parse content of request.")));
    };
    if body.is_empty() {
        return if method == Method::DELETE {
            Ok(Value::Null)
        } else {
            Err(reply(&Reply::error(rest::NO_BODY)))
        };
    }
    serde_json::from_slice(&body)
        .map_err(|_| reply(&Reply::error("Could not parse content of request.")))
}

/// Runs `operation` on the configuration in force and the request's JSON body, then saves and applies the result.
/// Changes run one at a time, off the async runtime (they may hash passwords).
async fn change<F>(layer: &Arc<Layer>, request: Request, operation: F) -> Response
where
    F: FnOnce(&SecurityConfig, &Value) -> rest::Changed + Send + 'static,
{
    let body = match json_body(request).await {
        Ok(body) => body,
        Err(refused) => return refused,
    };
    apply(layer, body, operation).await
}

/// [`change`] with a body that was read.
async fn apply<F>(layer: &Arc<Layer>, body: Value, operation: F) -> Response
where
    F: FnOnce(&SecurityConfig, &Value) -> rest::Changed + Send + 'static,
{
    if !layer.store.is_writable() {
        return reply(&Reply::forbidden(
            "security.source is \"files\": change the files in security.config_dir and restart",
        ));
    }
    let _one_at_a_time = layer.writes.lock().await;
    let config = layer.security.config();
    let before = serde_json::to_value(config.without_static()).unwrap_or_default();
    let outcome = tokio::task::spawn_blocking(move || operation(&config, &body)).await;
    let (config, answer) = match outcome {
        Ok(Ok(changed)) => changed,
        Ok(Err(refused)) => return reply(&refused),
        Err(_) => return reply(&Reply::internal("the change failed")),
    };
    if let Err(err) = validate::config(&config) {
        return reply(&Reply::error(&err.0));
    }
    let saved = match store::Store::config_bytes(&config) {
        Ok(bytes) => {
            let (file, _) = store::Store::FILES;
            let store = &layer.store;
            layer
                .persist(file, bytes, |bytes| store.write(file, bytes))
                .await
        }
        Err(err) => Err(err),
    };
    if let Err(err) = saved {
        tracing::error!("cannot save the security configuration: {err}");
        return reply(&Reply::internal(&format!("Error {err}")));
    }
    let after = serde_json::to_value(config.without_static()).unwrap_or_default();
    audit::compliance::internal_config_written(&before, &after);
    layer.security.replace(config);
    reply(&answer)
}

/// `GET|POST /_plugins/_security/authinfo`, for a request that asked for the tenant `tenant` with `certificate` by a user
/// who signs out of its identity provider at `sign_out`.
fn authinfo(
    config: &SecurityConfig,
    subject: &Subject,
    peer: Option<SocketAddr>,
    certificate: Option<&Certificate>,
    tenant: Option<&str>,
    sign_out: Option<&str>,
) -> Response {
    let user = &subject.user;
    reply(&Reply {
        status: 200,
        body: json!({
            "user": user.to_string(),
            "user_name": user.name,
            "user_requested_tenant": tenant,
            "remote_address": peer.map(|peer| peer.to_string()),
            "backend_roles": user.backend_roles,
            "custom_attribute_names": rest::account::attribute_names(subject),
            "roles": subject.roles(),
            "tenants": edgewit_security::tenants::map(config, subject),
            "principal": certificate.map(|certificate| &certificate.principal),
            "peer_certificates": certificate.map_or(0, |certificate| certificate.chain).to_string(),
            "sso_logout_url": sign_out,
        }),
    })
}

pub(super) fn reply(reply: &Reply) -> Response {
    let status = StatusCode::from_u16(reply.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, render::json(&reply.body, false)).into_response()
}

#[cfg(test)]
mod tests;
