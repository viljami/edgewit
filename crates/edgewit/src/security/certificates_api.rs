//! The certificates of the nodes, for administrators (ADR 0399): `GET api/certificates[/<node>]` of every node,
//! `GET api/ssl/certs` of this one, and `PUT api/ssl/{http,transport}/reloadcerts`, which reads its files again.

use axum::{
    extract::Request,
    http::{Method, Uri},
    middleware::Next,
    response::{IntoResponse, Response},
};
use edgewit_security::{Subject, certificate::Details, rest::Reply};
use serde_json::{Value, json};

use super::{
    Layer,
    api::{refuse_api, reply},
};
use crate::{error, tls::renew::Identity};

const INFO: &str = "ssl/certs/info";
const RELOAD: &str = "ssl/certs/reload";

/// Answers the endpoint `rest`, what comes after `api/`; `None` if there is none.
pub(super) async fn handle(
    layer: &Layer,
    subject: &Subject,
    rest: &[&str],
    (mut request, next): (Request, Next),
) -> Response {
    let (allowed, permission) = match rest {
        ["certificates"] | ["certificates", _] | ["ssl", "certs"] => (Method::GET, INFO),
        ["ssl", _, "reloadcerts"] => (Method::PUT, RELOAD),
        _ => return error::no_handler_sync(request.method(), request.uri()).into_response(),
    };
    if *request.method() != allowed {
        return error::method_not_allowed(&[allowed], request.method(), request.uri());
    }
    if let Some(refused) = refuse(layer, subject, permission) {
        return refused;
    }
    match rest {
        ["ssl", "certs"] => certs(layer),
        ["ssl", which, _] => reload(layer, which),
        _ => {
            if let Some(uri) = current(request.uri()) {
                *request.uri_mut() = uri;
            }
            next.run(request).await
        }
    }
}

/// Certificates need a `restapi:admin/…` permission of their own: access to the REST API is not enough.
fn refuse(layer: &Layer, subject: &Subject, permission: &str) -> Option<Response> {
    refuse_api(layer, subject, permission).or_else(|| {
        let action = format!("{}{permission}", edgewit_security::privileges::REST_ADMIN);
        let is_allowed = subject.privileges.allows_cluster(&action);
        (!is_allowed).then(|| reply(&Reply::forbidden("Access denied")))
    })
}

/// The path of `uri` under `/_plugins/` if it is an older one.
fn current(uri: &Uri) -> Option<Uri> {
    let path = uri.path_and_query()?.as_str();
    let rest = path.strip_prefix("/_opendistro/")?;
    format!("/_plugins/{rest}").parse().ok()
}

fn certs(layer: &Layer) -> Response {
    let own = layer.certificates.as_ref();
    let listed = |identity: Option<&std::sync::Arc<Identity>>| {
        let details = identity.map_or_else(Vec::new, |identity| identity.details());
        details.iter().map(described).collect::<Value>()
    };
    reply(&Reply {
        status: 200,
        body: json!({
            "http_certificates_list": listed(own.and_then(|own| own.http.get())),
            "transport_certificates_list": listed(own.and_then(|own| own.transport.get())),
        }),
    })
}

fn described(details: &Details) -> Value {
    json!({
        "issuer_dn": details.issuer_dn,
        "subject_dn": details.subject_dn,
        "san": details.san,
        "not_before": details.not_before,
        "not_after": details.not_after,
    })
}

fn reload(layer: &Layer, which: &str) -> Response {
    let own = layer.certificates.as_ref();
    let (identity, off) = match which {
        "http" => (
            own.and_then(|own| own.http.get()),
            "SSL for HTTP is disabled",
        ),
        "transport" => (
            own.and_then(|own| own.transport.get()),
            "SSL for transport is disabled",
        ),
        _ => {
            return reply(&Reply::forbidden(
                "invalid uri path, please use /_plugins/_security/api/ssl/http/reloadcerts or /_plugins/_security/api/ssl/transport/reloadcerts",
            ));
        }
    };
    let Some(identity) = identity else {
        return reply(&Reply::bad_request(off));
    };
    match identity.renew(&edgewit_core::ingest::timestamp()) {
        Ok(()) => {
            tracing::info!("the {which} certificate was read again");
            reply(&Reply {
                status: 200,
                body: json!({"message": format!("updated {which} certs")}),
            })
        }
        Err(why) => reply(&Reply::bad_request(&why)),
    }
}

#[cfg(test)]
mod tests;
