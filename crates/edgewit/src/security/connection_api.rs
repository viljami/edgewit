//! What the security plugin tells of a connection (ADR 0399): `whoami` and `whoamiprotected`, whose certificate the client
//! showed, `sslinfo`, how the connection is secured, and `tenantinfo`, which tenants have saved objects.

use std::sync::Arc;

use axum::{
    extract::Request,
    http::{Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use edgewit_security::{Subject, certificate::Certificate, rest::Reply, tenancy};
use serde_json::{Map, Value, json};

use super::{Layer, api, audit, no_permissions};
use crate::{error, params, tls::session::Session};

/// Either of them allows `whoamiprotected`.
const WHO_AM_I: [&str; 2] = [
    "cluster:admin/opendistro_security/whoamiprotected",
    "security:whoamiprotected",
];

/// The role whose users may ask for `tenantinfo`, besides the user of the Dashboards server.
const DASHBOARDS_ROLE: &str = "kibana_server";

/// The answer to `request` for the endpoint `rest` if it needs no credentials.
pub(super) fn without_credentials(rest: &[String], request: &Request) -> Option<Response> {
    let [endpoint] = rest else {
        return None;
    };
    match (endpoint.as_str(), request.method()) {
        ("health", method) => Some(api::health(method)),
        ("whoami", &Method::GET | &Method::POST) => Some(who_am_i(request)),
        ("whoami", method) => Some(error::method_not_allowed(
            &[Method::POST, Method::GET],
            method,
            request.uri(),
        )),
        _ => None,
    }
}

/// The certificate that the client of `request` showed.
fn shown(request: &Request) -> Option<&Certificate> {
    request
        .extensions()
        .get::<Arc<Certificate>>()
        .map(Arc::as_ref)
}

/// Nobody is an administrator by their certificate here, and no certificate is known as that of a node.
fn who_am_i(request: &Request) -> Response {
    if request.extensions().get::<Session>().is_none() {
        return (StatusCode::FORBIDDEN, "No security data").into_response();
    }
    api::reply(&Reply {
        status: 200,
        body: json!({
            "dn": shown(request).map(|certificate| &certificate.principal),
            "is_admin": false,
            "is_node_certificate_request": false,
        }),
    })
}

/// `GET /_plugins/_security/whoamiprotected`
pub(super) fn who_am_i_protected(subject: &Subject, request: &Request) -> Response {
    let mut allowed = WHO_AM_I.iter();
    if !allowed.any(|action| subject.privileges.allows_cluster(action)) {
        let either = format!("any of [{}]", WHO_AM_I.join(", "));
        audit::missing_privileges(WHO_AM_I[1], "");
        let why = no_permissions(&[either.as_str()], &subject.user);
        return (StatusCode::FORBIDDEN, why).into_response();
    }
    who_am_i(request)
}

/// Whether `uri` is under `/_opendistro/`, the only place where OpenSearch has `sslinfo`.
pub(super) fn is_legacy(uri: &Uri) -> bool {
    uri.path().starts_with("/_opendistro/")
}

/// `GET /_opendistro/_security/sslinfo[?show_dn=true]`
pub(super) fn ssl_info(layer: &Layer, request: &Request) -> Response {
    let session = request.extensions().get::<Session>();
    let certificate = shown(request);
    let provider = session.map(|_| "rustls");
    let mut body = json!({
        "principal": certificate.map(|certificate| &certificate.principal),
        "peer_certificates": certificate.map_or(0, |certificate| certificate.chain).to_string(),
        "ssl_protocol": session.and_then(|session| session.protocol.as_deref()),
        "ssl_cipher": session.and_then(|session| session.cipher.as_deref()),
        "ssl_provider_http": provider,
        "ssl_provider_transport_server": "rustls",
        "ssl_provider_transport_client": "rustls",
    });
    let query = params::pairs(request.uri());
    match params::boolean(&query, "show_dn") {
        Ok(Some(true)) => {
            let http = layer.certificates.as_ref().and_then(|own| own.http.get());
            let own = http.filter(|_| session.is_some()).map(|identity| {
                let details = identity.details().into_iter();
                details.map(|one| one.subject_dn).collect::<Vec<_>>()
            });
            let subjects = certificate.map(|certificate| &certificate.subjects);
            body["peer_certificates_list"] = json!(subjects);
            body["local_certificates_list"] = json!(own);
        }
        Ok(_) => {}
        Err(refused) => return refused.into_response(),
    }
    api::reply(&Reply { status: 200, body })
}

/// `GET|POST /_plugins/_security/tenantinfo`: which index or alias has the saved objects of which tenant.
pub(super) fn tenant_info(layer: &Layer, subject: &Subject) -> Response {
    let config = layer.security.config();
    let dashboards = layer.dashboards.get();
    let name = &subject.user.name;
    let mapping = config.roles_mapping.get(DASHBOARDS_ROLE);
    if *name != dashboards.server_username
        && !mapping.is_some_and(|mapping| mapping.users.contains(name))
    {
        return (StatusCode::FORBIDDEN, "").into_response();
    }
    let indices = layer.engine.catalog().list();
    let names = indices
        .iter()
        .flat_map(|meta| meta.aliases.keys().chain([&meta.name]));
    let tenants: Map<String, Value> = names
        .filter_map(|name| {
            let tenants = config.tenants.keys();
            let tenant = tenancy::tenant_of(&dashboards.index, name, tenants)?;
            Some((name.clone(), tenant.into()))
        })
        .collect();
    api::reply(&Reply {
        status: 200,
        body: tenants.into(),
    })
}

#[cfg(test)]
mod tests;
