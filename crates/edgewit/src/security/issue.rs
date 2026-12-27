//! `POST /_plugins/_security/api/generateonbehalfoftoken` (ADR 0399): a token with which a service acts as the caller, for
//! ten minutes at most.

use std::sync::Arc;

use axum::{
    extract::Request,
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
};
use edgewit_security::{Subject, jwt, onbehalf, rest::Reply};
use serde_json::json;

use super::{Layer, api, no_permissions, sign_in::now};
use crate::error;

/// On a request whose user signed in with a token on its behalf.
#[derive(Clone, Copy)]
pub(super) struct ByToken;

impl Layer {
    /// The user of the token in the `Authorization` header `value`, if this cluster issued it.
    pub(super) fn on_behalf(
        &self,
        value: &str,
        host: Option<std::net::IpAddr>,
    ) -> Option<Arc<Subject>> {
        let methods = self.methods();
        let keys = methods.authc.on_behalf.as_ref()?;
        let user = keys.user(jwt::bearer(value)?, &self.cluster_name, now())?;
        let config = self.security.config();
        Some(Arc::new(self.security.subject(&config, user, host)))
    }
}

/// Whether the user of `request` signed in with a token on its behalf.
pub(super) fn by_token(request: &Request) -> bool {
    request.extensions().get::<ByToken>().is_some()
}

/// Answers the request of `subject` for a token.
pub(super) async fn handle(layer: &Layer, subject: &Subject, request: Request) -> Response {
    let method = request.method();
    if *method != Method::POST {
        return error::method_not_allowed(&[Method::POST], method, request.uri());
    }
    if !subject.privileges.allows_cluster(onbehalf::CREATE) {
        super::audit::missing_privileges(onbehalf::CREATE, "");
        let why = no_permissions(&[onbehalf::CREATE], &subject.user);
        return (StatusCode::FORBIDDEN, why).into_response();
    }
    if by_token(&request) {
        return (StatusCode::FORBIDDEN, onbehalf::NO_TOKENS).into_response();
    }
    let methods = layer.methods();
    let Some(keys) = &methods.authc.on_behalf else {
        return (StatusCode::BAD_REQUEST, onbehalf::DISABLED).into_response();
    };
    let body = match api::json_body(request).await {
        Ok(body) => body,
        Err(refused) => return refused,
    };
    let (status, body) = match keys.issue(&body, subject, &layer.cluster_name, now()) {
        Ok(issued) => (
            200,
            json!({
                "user": subject.user.name,
                "authenticationToken": issued.token,
                "durationSeconds": issued.seconds,
            }),
        ),
        Err(why) => (400, json!({"error": why})),
    };
    api::reply(&Reply { status, body })
}
