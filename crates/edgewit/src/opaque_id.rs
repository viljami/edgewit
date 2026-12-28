//! The names of a request: `X-Opaque-Id`, the client's own, and `X-Request-Id`, which a proxy or another service gave it on
//! its way. Both come back in the answer's headers and show in the tasks that the request started, so that a slow one can be
//! traced to who asked.
//! <https://docs.opensearch.org/3.10/api-reference/common-parameters/#x-opaque-id>

use std::sync::atomic::{AtomicUsize, Ordering};

use axum::{
    Router,
    extract::Request,
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};

use crate::error::OpenSearchError;

/// The header, as OpenSearch shows it in a task.
pub const HEADER: &str = "X-Opaque-Id";

/// The other one.
pub const REQUEST: &str = "X-Request-Id";

/// The cluster setting for how many characters a `X-Request-Id` may have.
pub(crate) const LENGTH: &str = "http.request_id.max_length";

/// What it is without the setting.
const DEFAULT_LENGTH: usize = 128;

static LONGEST: AtomicUsize = AtomicUsize::new(DEFAULT_LENGTH);

/// Lets a `X-Request-Id` have `length` characters.
pub(crate) fn set_longest(length: Option<usize>) {
    LONGEST.store(length.unwrap_or(DEFAULT_LENGTH), Ordering::Relaxed);
}

/// The names of one request.
#[derive(Debug, Clone, Default)]
struct Names {
    opaque: Option<HeaderValue>,
    request: Option<HeaderValue>,
}

impl Names {
    fn of(headers: &HeaderMap) -> Self {
        Self {
            opaque: headers.get(HEADER).cloned(),
            request: headers.get(REQUEST).cloned(),
        }
    }

    const fn is_empty(&self) -> bool {
        self.opaque.is_none() && self.request.is_none()
    }

    /// Those that are given, as headers.
    fn given(self) -> impl Iterator<Item = (HeaderName, HeaderValue)> {
        let opaque = self
            .opaque
            .map(|name| (HeaderName::from_static("x-opaque-id"), name));
        let request = self
            .request
            .map(|name| (HeaderName::from_static("x-request-id"), name));
        opaque.into_iter().chain(request)
    }
}

tokio::task_local! {
    static CURRENT: Names;
}

/// `router` with the names kept for the tasks of each request and sent back. A request with a bad one is refused.
pub fn layer<S: Clone + Send + Sync + 'static>(router: Router<S>) -> Router<S> {
    router.layer(middleware::from_fn(
        async |request: Request, next: Next| match check(
            request.headers(),
            LONGEST.load(Ordering::Relaxed),
        ) {
            Ok(()) => keep(request, next).await,
            Err(refused) => {
                let names = Names::of(request.headers());
                with(refused, names)
            }
        },
    ))
}

/// [`layer`] for the parts of requests that another node has checked.
pub(crate) fn layer_between<S: Clone + Send + Sync + 'static>(router: Router<S>) -> Router<S> {
    router.layer(middleware::from_fn(keep))
}

async fn keep(request: Request, next: Next) -> Response {
    let names = Names::of(request.headers());
    if names.is_empty() {
        return next.run(request).await;
    }
    let response = CURRENT.scope(names.clone(), next.run(request)).await;
    with(response, names)
}

fn with(mut response: Response, names: Names) -> Response {
    for (header, name) in names.given() {
        response.headers_mut().insert(header, name);
    }
    response
}

/// Refuses two names in one header, and a `X-Request-Id` that is empty or has more than `longest` characters.
fn check(headers: &HeaderMap, longest: usize) -> Result<(), Response> {
    for header in [HEADER, REQUEST] {
        let mut names = headers.get_all(header).iter();
        let first = names.next();
        if names.any(|name| Some(name) != first) {
            let error = format!("multiple values for single-valued header [{header}].");
            let body = json!({"error": error, "status": 400});
            return Err((StatusCode::BAD_REQUEST, axum::Json(body)).into_response());
        }
    }
    let Some(name) = headers.get(REQUEST) else {
        return Ok(());
    };
    let name = text(name);
    let length = name.encode_utf16().count();
    let reason = if name.trim().is_empty() {
        "X-Request-Id should not be null or empty".to_owned()
    } else if length > longest {
        format!("X-Request-Id length [{length}] exceeds maximum allowed length [{longest}]")
    } else {
        return Ok(());
    };
    Err(OpenSearchError::illegal_argument(reason).into())
}

fn text(name: &HeaderValue) -> String {
    String::from_utf8_lossy(name.as_bytes()).into_owned()
}

/// `call` for another thread, where [`current`] stays what it is here.
pub fn carried<T>(call: impl FnOnce() -> T) -> impl FnOnce() -> T {
    let names = CURRENT.try_with(Clone::clone).ok();
    move || match names {
        Some(names) => CURRENT.sync_scope(names, call),
        None => call(),
    }
}

/// [`carried`] for `work` that goes on in a task of its own.
pub fn carried_on<F: Future>(work: F) -> impl Future<Output = F::Output> {
    let names = CURRENT.try_with(Clone::clone).ok();
    async move {
        match names {
            Some(names) => CURRENT.scope(names, work).await,
            None => work.await,
        }
    }
}

/// The headers for a request to another node, which does a part of the one that runs here.
#[must_use]
pub fn headers() -> HeaderMap {
    let names = CURRENT.try_with(Clone::clone).unwrap_or_default();
    names.given().collect()
}

/// The name that the client gave the request which runs here.
#[must_use]
pub fn current() -> Option<String> {
    let name = CURRENT.try_with(|names| names.opaque.as_ref().map(text));
    name.ok().flatten()
}

/// The names of the request which runs here, as a task shows them.
#[must_use]
pub fn shown() -> Value {
    let names = CURRENT.try_with(Clone::clone).unwrap_or_default();
    let mut shown = json!({});
    for (header, name) in [(HEADER, names.opaque), (REQUEST, names.request)] {
        if let Some(name) = name {
            shown[header] = text(&name).into();
        }
    }
    shown
}

#[cfg(test)]
mod tests;
