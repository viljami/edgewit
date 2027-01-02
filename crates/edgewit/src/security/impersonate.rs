//! Acting as another user: the header `opendistro_security_impersonate_as` names whom, and
//! `security.authcz.rest_impersonation_user` says who may be whom (ADR 0514). The request then has the roles of that
//! user, and no others.
//! <https://docs.opensearch.org/latest/security/access-control/impersonation/>

use std::{collections::BTreeMap, net::IpAddr, sync::Arc};

use axum::{
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
};
use edgewit_security::{Subject, authc::Method, pattern::Patterns, user::User};
use serde_json::json;

use super::{Layer, methods::Methods};

const HEADER: &str = "opendistro_security_impersonate_as";

/// By the name of a user, the names of those it may act as.
#[derive(Debug, Default)]
pub(super) struct Rules(BTreeMap<String, Patterns>);

impl Rules {
    pub(super) fn new(users: &BTreeMap<String, Vec<String>>) -> Self {
        let users = users.iter().map(|(name, others)| {
            let others = Patterns::new(others.iter().map(String::as_str));
            (name.clone(), others)
        });
        Self(users.collect())
    }

    fn allow(&self, name: &str, other: &str) -> bool {
        self.0.get(name).is_some_and(|others| others.matches(other))
    }
}

impl Layer {
    /// Whom `subject` acts as in a request with `headers` from `host`: itself, unless they name another user.
    ///
    /// # Errors
    ///
    /// The 403 when it may not act as that user, or there is none of that name.
    pub(super) async fn acting(
        &self,
        methods: &Methods,
        subject: Arc<Subject>,
        headers: &HeaderMap,
        host: Option<IpAddr>,
    ) -> Result<Arc<Subject>, Response> {
        let Some(other) = headers.get(HEADER).filter(|name| !name.is_empty()) else {
            return Ok(subject);
        };
        let name = &subject.user.name;
        let other = String::from_utf8_lossy(other.as_bytes());
        if !self.impersonation.allow(name, &other) {
            tracing::warn!("{name:?} may not act as {other:?}");
            return Err(refused(&format!(
                "'{name}' is not allowed to impersonate as '{other}'"
            )));
        }
        let Some(user) = self.named(methods, &other).await else {
            return Err(refused(&format!("No such user:{other}")));
        };
        tracing::debug!("{name:?} acts as {other:?}");
        Ok(self.admit(methods, user, host).await)
    }

    /// The user `name` of the first domain that knows its users and has this one.
    async fn named(&self, methods: &Methods, name: &str) -> Option<User> {
        for domain in &methods.authc.domains {
            let user = match &domain.method {
                Method::Internal => self
                    .security
                    .config()
                    .internal_users
                    .get(name)
                    .map(|user| User::internal(name, user)),
                Method::Ldap(_) => methods.directories.find(&domain.name, name).await,
                _ => None,
            };
            if user.is_some() {
                return user;
            }
        }
        None
    }
}

/// OpenSearch's answer, which is not shaped as its other errors.
fn refused(reason: &str) -> Response {
    let body = json!({"error": {"status": "error", "reason": reason}});
    (StatusCode::FORBIDDEN, axum::Json(body)).into_response()
}

#[cfg(test)]
mod tests;
