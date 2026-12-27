//! The allowlist (ADR 0420): the requests that are answered when it is on, and `/_plugins/_security/api/allowlist`, which
//! shows and changes it. Whoever may change it can always do so, because Edgewit has no certificate of an administrator
//! that the list does not apply to.

use std::sync::{Arc, PoisonError, RwLock};

use axum::{
    extract::Request,
    http::{Method, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use edgewit_security::{
    Subject,
    action::{Access, percent_decode},
    allowlist::Allowlist,
    rest::{self, Reply},
};
use serde_json::{Value, json};

use super::{
    Layer,
    api::{json_body, may, refuse_own, reply},
    audit::compliance::internal_config_written,
    store::ALLOWLIST_FILE,
};
use crate::{error, render};

/// The permission to see and change it: `restapi:admin/allowlist`.
const PERMISSION: &str = "allowlist";

/// The list in force.
#[derive(Default)]
pub struct InForce(RwLock<Arc<Allowlist>>);

impl InForce {
    pub fn replace(&self, list: Allowlist) {
        *self.0.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(list);
    }

    fn get(&self) -> Arc<Allowlist> {
        Arc::clone(&self.0.read().unwrap_or_else(PoisonError::into_inner))
    }
}

/// On a request: what the client asked for, which the list is about. Edgewit sends itself others for it, such as the
/// search of a template, with the same extensions.
#[derive(Clone)]
struct Asked(Method, Uri);

/// Has `request` say what the client asked for.
pub fn note<B>(request: &mut axum::http::Request<B>) {
    let asked = Asked(request.method().clone(), request.uri().clone());
    request.extensions_mut().insert(asked);
}

/// The 403 to `request` for `access` if the list does not have it. `subject` is who signed in.
pub(super) fn refuse(
    layer: &Layer,
    subject: Option<&Subject>,
    access: &Access,
    request: &Request,
) -> Option<Response> {
    let list = layer.allowlist.get();
    if !list.enabled {
        return None;
    }
    let asked = request.extensions().get();
    let (method, uri) = asked.map_or((request.method(), request.uri()), |Asked(method, uri)| {
        (method, uri)
    });
    if list.allows(method.as_str(), &percent_decode(uri.path())) {
        return None;
    }
    let is_its_own = matches!(access, Access::SecurityApi(rest) if *rest == ["api", "allowlist"]);
    if is_its_own && subject.is_some_and(|subject| may(subject, PERMISSION)) {
        return None;
    }
    let why = format!("{method} {} API not allowlisted", uri.path());
    let body = json!({"error": why, "status": "FORBIDDEN"});
    Some((StatusCode::FORBIDDEN, render::json(&body, false)).into_response())
}

/// Answers `/api/allowlist`.
pub(super) async fn handle(layer: &Layer, subject: &Subject, request: Request) -> Response {
    let method = request.method().clone();
    // OpenSearch has no older path for it.
    if !request.uri().path().starts_with("/_plugins/") {
        return error::no_handler_sync(&method, request.uri()).into_response();
    }
    let operation = match method {
        Method::GET => None,
        Method::PUT => Some(rest::allowlist::put as fn(&Allowlist, &Value) -> _),
        Method::PATCH => Some(rest::allowlist::patch as fn(&Allowlist, &Value) -> _),
        _ => {
            let allowed = [Method::PUT, Method::PATCH, Method::GET];
            return error::method_not_allowed(&allowed, &method, request.uri());
        }
    };
    if let Some(refused) = refuse_own(layer, subject, PERMISSION) {
        return refused;
    }
    match operation {
        None => reply(&rest::allowlist::get(&layer.allowlist.get())),
        Some(operation) => change(layer, request, operation).await,
    }
}

/// Applies `operation` to the list in force and the JSON body, then saves and applies the result. Changes run one at a time,
/// with the other changes of the security configuration.
async fn change(
    layer: &Layer,
    request: Request,
    operation: fn(&Allowlist, &Value) -> rest::allowlist::Changed,
) -> Response {
    let body = match json_body(request).await {
        Ok(body) => body,
        Err(refused) => return refused,
    };
    if !layer.store.is_writable() {
        return reply(&Reply::forbidden(
            "security.source is \"files\": change allowlist.yml in security.config_dir and restart",
        ));
    }
    let _one_at_a_time = layer.writes.lock().await;
    let current = layer.allowlist.get();
    let (list, answer) = match operation(&current, &body) {
        Ok(changed) => changed,
        Err(refused) => return reply(&refused),
    };
    if let Err(failed) = layer.save(ALLOWLIST_FILE, &list).await {
        return failed;
    }
    let document = |list: &Allowlist| json!({"allowlist": {"config": list}});
    internal_config_written(&document(&current), &document(&list));
    layer.allowlist.replace(list);
    reply(&answer)
}

#[cfg(test)]
mod tests;
