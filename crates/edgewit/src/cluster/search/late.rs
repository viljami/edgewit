//! The time of a search over several nodes (ADR 0115). Every node reads the search's `timeout` in its body and stops by
//! itself; a node that stopped early says so in the header [`HEADER`] of its answer, whose body an older node reads
//! as before. What the coordinating node runs after the first answers gets the time that is left.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use axum::{
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use edgewit_core::stop;
use serde::Serialize;
use serde_json::Value;

use crate::search::timeout;

/// Set on the answer of a node whose search stopped at its timeout.
const HEADER: HeaderName = HeaderName::from_static("x-edgewit-timed-out");

/// A node's `answer` to the coordinating node, in `postcard`.
pub fn respond<T: Serialize>(answer: &T, late: bool) -> Response {
    let Ok(bytes) = postcard::to_allocvec(answer) else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let mut response = bytes.into_response();
    if late {
        response
            .headers_mut()
            .insert(HEADER, HeaderValue::from_static("true"));
    }
    response
}

/// Whether the node that answered with `headers` stopped early.
pub fn stopped(headers: &HeaderMap) -> bool {
    headers.contains_key(HEADER)
}

/// The time left of a search for those it runs one after another, and whether any of them stopped early.
pub struct Left {
    until: Option<Instant>,
    late: AtomicBool,
}

impl Left {
    /// From now on, `timeout` to find documents.
    pub fn to_find(timeout: Option<Duration>) -> Self {
        Self {
            until: timeout.and_then(|timeout| Instant::now().checked_add(timeout)),
            late: AtomicBool::new(false),
        }
    }

    /// From now on, `timeout` to find documents and the time after it to show them.
    pub fn to_show(timeout: Option<Duration>) -> Self {
        Self::to_find(timeout.map(|timeout| timeout.saturating_add(stop::grace(timeout))))
    }

    /// Whether no time is left: what is not done yet is left out.
    pub fn over(&self) -> bool {
        let over = self.until.is_some_and(|until| Instant::now() >= until);
        self.stopped(over);
        over
    }

    /// The search `body` with the time left as its `timeout`.
    pub fn limit(&self, body: Vec<u8>) -> Vec<u8> {
        let Some(until) = self.until else {
            return body;
        };
        let left = until.saturating_duration_since(Instant::now());
        timeout::with(&body, "timeout", &format!("{}ms", left.as_millis()).into())
    }

    /// Remembers whether one of the searches stopped early.
    pub fn stopped(&self, late: bool) {
        self.late.fetch_or(late, Ordering::Relaxed);
    }

    /// Whether one of the searches stopped early.
    pub fn late(&self) -> bool {
        self.late.load(Ordering::Relaxed)
    }

    /// Says in `body`, the whole search's answer, when one of its searches stopped early.
    pub fn show(&self, body: &mut Value) {
        if self.late() {
            body["timed_out"] = Value::Bool(true);
        }
    }
}
