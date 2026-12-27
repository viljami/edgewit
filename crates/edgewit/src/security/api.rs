//! The security plugin's REST endpoints under `/_plugins/_security/` (and the legacy `/_opendistro/_security/`):
//! `health`, `authinfo`, `dashboardsinfo`, `api/account`, `api/permissionsinfo`, `api/tenancy/config`,
//! `api/securityconfig`, `api/cache`, and
//! `api/{internalusers,roles,rolesmapping,actiongroups,tenants}` with GET, PUT, DELETE and PATCH. The rules are `edgewit_security::rest`'s; this module reads bodies, checks REST API
//! access, and saves and applies changes one at a time.

use std::{net::SocketAddr, sync::Arc};

use axum::{
    body::to_bytes,
    extract::Request,
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
};
use edgewit_security::{
    Kind, SecurityConfig, Subject, apitoken, certificate::Certificate, privileges::REST_ADMIN,
    rest, rest::Reply, validate,
};
use serde_json::{Value, json};

use super::{Layer, audit, audit_api, store, tokens};
use crate::{error, render};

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
    request: Request,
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
            let sign_out = layer.sign_out_address(subject).await;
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
        (["api", "tenancy", "config"], method) => {
            super::dashboards_api::config(layer, subject, method)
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
        (["api", "audit"] | ["api", "audit", "config"], _) => {
            audit_api::handle(layer, subject, parts.len() == 3, request).await
        }
        (["api", "securityconfig"] | ["api", "securityconfig", "config"], _) => {
            super::config_api::handle(layer, subject, parts.len() == 3, &request)
        }
        (["api", "cache"], &Method::DELETE) => super::cache_api::flush(layer, subject, None).await,
        (["api", "cache", "user", name], &Method::DELETE) => {
            super::cache_api::flush(layer, subject, Some(name)).await
        }
        (["api", kind] | ["api", kind, _], _) if Kind::from_segment(kind).is_some() => {
            let kind = Kind::from_segment(kind).unwrap_or(Kind::Roles);
            let name = parts.get(2).map(|name| (*name).to_owned());
            resource(layer, subject, kind, name, request).await
        }
        _ => error::no_handler_sync(&method, request.uri()).into_response(),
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
    let caller = rest::Caller {
        admin: subject
            .privileges
            .allows_cluster(&format!("{REST_ADMIN}{}", kind.meta_type())),
    };
    let policy = layer.security.policy();
    match request.method().clone() {
        Method::GET => reply(&rest::get(
            &layer.security.config(),
            kind,
            name.as_deref(),
            caller,
        )),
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

/// Whether `subject` may use the REST API: a role in `security.restapi_roles_enabled`, or the `endpoint`'s
/// `restapi:admin/…` permission.
pub(super) fn has_api_access(layer: &Layer, subject: &Subject, endpoint: Option<&str>) -> bool {
    subject
        .roles()
        .iter()
        .any(|role| layer.restapi_roles.contains(role))
        || endpoint.is_some_and(|endpoint| {
            subject
                .privileges
                .allows_cluster(&format!("{REST_ADMIN}{endpoint}"))
        })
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
            Err(reply(&Reply::error(
                "Request body required for this action.",
            )))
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
