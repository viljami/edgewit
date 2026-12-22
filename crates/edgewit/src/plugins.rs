//! Sidecar plugins (ADR 0051): requests under `/_plugins/<name>` for a configured sidecar go to that sidecar, a
//! separate process, instead of Edgewit's own routes.
//!
//! The security layer runs first: it signs the caller in and checks [`action`] for the path, so a sidecar only sees
//! requests the caller may make. The request is then sent on as it came (method, path, query, headers and a streamed
//! body), without the caller's credentials and with who the caller is in [`USER`] and [`ROLES`]. The sidecar's answer
//! is streamed back as it is. A sidecar that cannot be reached answers 502, one too slow to start its answer 504.

#[cfg(test)]
mod tests;

use std::{sync::Arc, time::Duration};

use axum::{
    Router,
    body::Body,
    extract::{Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, Method, Uri, Version},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use hyper_util::{
    client::legacy::{Client, connect::HttpConnector},
    rt::TokioExecutor,
};

use crate::{
    config::plugins::{Plugins, Sidecar},
    error::OpenSearchError,
    security::Caller,
};

/// The header that names the signed-in user to a sidecar. Absent when security is off.
pub const USER: &str = "x-edgewit-user";

/// The header that lists the signed-in user's roles to a sidecar, comma-separated. Absent when security is off.
pub const ROLES: &str = "x-edgewit-roles";

/// Request headers never sent to a sidecar: the caller's credentials, the identity headers a caller could forge, and
/// the hop-by-hop headers of the connection to Edgewit.
const DROPPED: &[&str] = &[
    "authorization",
    "proxy-authorization",
    "cookie",
    "host",
    "connection",
    "keep-alive",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
    "proxy-connection",
    USER,
    ROLES,
];

/// Hop-by-hop headers of the sidecar's answer, not passed back to the caller.
const HOP_BY_HOP: &[&str] = &[
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

/// The configured sidecars and the client that reaches them.
pub struct Sidecars {
    list: Vec<Sidecar>,
    client: Client<HttpConnector, Body>,
    timeout: Duration,
}

impl Sidecars {
    /// The sidecars `plugins` configures, or `None` when there are none.
    ///
    /// # Errors
    ///
    /// The reason an entry of `plugins.sidecars` is refused.
    pub fn new(plugins: &Plugins) -> Result<Option<Arc<Self>>, String> {
        let sidecars = plugins.parsed()?;
        if sidecars.is_empty() {
            return Ok(None);
        }
        Ok(Some(Arc::new(Self {
            list: sidecars,
            client: Client::builder(TokioExecutor::new()).build_http(),
            timeout: Duration::from_secs(plugins.timeout_secs),
        })))
    }

    /// The sidecars, in configuration order.
    #[must_use]
    pub fn sidecars(&self) -> &[Sidecar] {
        &self.list
    }

    /// The names of the sidecars, which the security layer needs to classify their paths.
    #[must_use]
    pub fn names(&self) -> Vec<String> {
        self.list
            .iter()
            .map(|sidecar| sidecar.name.clone())
            .collect()
    }
}

/// The name in `names` that owns `path`: `/_plugins/<name>` or anything under it.
#[must_use]
pub fn owner<'a>(names: &'a [String], path: &str) -> Option<&'a str> {
    let segment = plugin_segment(path)?;
    names
        .iter()
        .map(String::as_str)
        .find(|name| *name == segment)
}

/// The `<name>` of a `/_plugins/<name>[/…]` path, as written (not percent-decoded).
fn plugin_segment(path: &str) -> Option<&str> {
    path.strip_prefix("/_plugins/")?.split('/').next()
}

/// The cluster permission a `method` request to the sidecar `name` needs: `cluster:admin/edgewit/plugins/<name>/read`
/// for GET and HEAD, `…/write` for anything else.
#[must_use]
pub fn action(method: &Method, name: &str) -> String {
    let access = if matches!(*method, Method::GET | Method::HEAD) {
        "read"
    } else {
        "write"
    };
    format!("cluster:admin/edgewit/plugins/{name}/{access}")
}

/// `router` with the paths of `sidecars` forwarded to them. Goes inside the security layer, which checks
/// [`action`] first.
pub fn layer(router: Router, sidecars: Arc<Sidecars>) -> Router {
    router.layer(middleware::from_fn_with_state(sidecars, intercept))
}

async fn intercept(
    State(sidecars): State<Arc<Sidecars>>,
    request: Request,
    next: Next,
) -> Response {
    let segment = plugin_segment(request.uri().path());
    let found = sidecars
        .list
        .iter()
        .find(|sidecar| segment == Some(sidecar.name.as_str()));
    match found {
        Some(sidecar) => forward(&sidecars, sidecar, request)
            .await
            .unwrap_or_else(IntoResponse::into_response),
        None => next.run(request).await,
    }
}

/// Sends `request` to `sidecar` and returns its answer.
async fn forward(
    sidecars: &Sidecars,
    sidecar: &Sidecar,
    request: Request,
) -> Result<Response, OpenSearchError> {
    let (mut parts, body) = request.into_parts();
    let path = parts.uri.path_and_query().map_or("/", |path| path.as_str());
    parts.uri = format!("{}{path}", sidecar.url)
        .parse::<Uri>()
        .map_err(|_| OpenSearchError::illegal_argument("invalid request path"))?;
    let caller = parts.extensions.remove::<Caller>();
    let mut headers = drop_headers(parts.headers, DROPPED);
    if let Some(Caller(subject)) = caller {
        let roles: Vec<&str> = subject.roles().iter().map(String::as_str).collect();
        for (name, value) in identity_headers(&sidecar.name, &subject.user.name, &roles)? {
            headers.insert(name, value);
        }
    }
    parts.headers = headers;
    parts.version = Version::HTTP_11;
    let name = &sidecar.name;
    let sent = sidecars.client.request(Request::from_parts(parts, body));
    let answer = tokio::time::timeout(sidecars.timeout, sent)
        .await
        .map_err(|_| {
            OpenSearchError::timeout(format!(
                "sidecar plugin [{name}] did not answer within {} s",
                sidecars.timeout.as_secs()
            ))
        })?
        .map_err(|err| {
            tracing::warn!("sidecar plugin [{name}] at {}: {err}", sidecar.url);
            OpenSearchError::plugin_unavailable(format!("sidecar plugin [{name}] is unavailable"))
        })?;
    let (mut parts, body) = answer.into_parts();
    parts.headers = drop_headers(parts.headers, HOP_BY_HOP);
    Ok(Response::from_parts(parts, Body::new(body)))
}

/// `headers` without those named in `names`.
fn drop_headers(mut headers: HeaderMap, names: &[&str]) -> HeaderMap {
    for name in names {
        headers.remove(*name);
    }
    headers
}

/// The [`USER`] and [`ROLES`] headers that tell `sidecar` who the caller is.
///
/// A sidecar authorizes against these, so the caller's identity must reach it faithfully. It cannot when a name holds
/// a byte no header value may carry (a control character such as CR or LF), or when a role name holds the `,` that
/// separates the roles in [`ROLES`] (which would add or hide a role for a parser that splits on it). Edgewit then
/// refuses the request with a 403 rather than forward a request whose identity it could not convey, since silently
/// dropping or garbling it could let the sidecar act on the wrong user or roles. Role and user names are otherwise as
/// permissive as OpenSearch's, so only these pathological names are turned away.
fn identity_headers(
    sidecar: &str,
    user: &str,
    roles: &[&str],
) -> Result<[(HeaderName, HeaderValue); 2], OpenSearchError> {
    if let Some(role) = roles.iter().find(|role| role.contains(',')) {
        return Err(identity_error(
            sidecar,
            &format!("a role name holds ',', which separates the roles in [{ROLES}]: [{role}]"),
        ));
    }
    Ok([
        (
            HeaderName::from_static(USER),
            identity_value(sidecar, USER, user)?,
        ),
        (
            HeaderName::from_static(ROLES),
            identity_value(sidecar, ROLES, &roles.join(","))?,
        ),
    ])
}

/// `value` as a header value, or a 403 naming `header` when it holds a byte a header value cannot.
fn identity_value(
    sidecar: &str,
    header: &str,
    value: &str,
) -> Result<HeaderValue, OpenSearchError> {
    HeaderValue::from_str(value).map_err(|_| {
        identity_error(
            sidecar,
            &format!("[{header}] cannot be built from the caller's identity"),
        )
    })
}

/// A 403 that names `sidecar`, for a caller whose identity cannot be conveyed to it.
fn identity_error(sidecar: &str, detail: &str) -> OpenSearchError {
    OpenSearchError::security(format!(
        "cannot forward to sidecar [{sidecar}] with the caller's identity: {detail}"
    ))
}
