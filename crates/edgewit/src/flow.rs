//! Workflows (ADR 0430): `_plugins/_flow_framework`, as the Flow Framework plugin of OpenSearch answers it. What a template says
//! is `edgewit-flow`; here are the API ([`templates`], [`search`], [`work`]), the file ([`store`]), and what carries the steps out
//! ([`run`]) and takes away what they made ([`remove`]). Every step is a request to the API of the cluster, with the rights of
//! the user who asked for it.

mod remove;
mod run;
pub mod search;
pub mod store;
pub mod templates;
pub mod work;

use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use axum::{
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
};
use edgewit_flow::{Refusal, act::Request};
use edgewit_security::Subject;
use serde_json::Value;
use utoipa_axum::{router::OpenApiRouter, routes};

use crate::{
    documented,
    error::OpenSearchError,
    internal::{self, Failed},
    node::Node,
    params, render,
    sm_jobs::encode,
    state::AppState,
};

/// Where the paths of the API begin.
pub(crate) const PATH: &str = "/_plugins/_flow_framework/";

/// Whether the cluster has workflows.
pub const ENABLED: &str = "plugins.flow_framework.enabled";
/// How many there can be, and how many steps each may have.
pub const MOST: &str = "plugins.flow_framework.max_workflows";
pub const MOST_STEPS: &str = "plugins.flow_framework.max_workflow_steps";

type Params = Vec<(String, String)>;

/// What the workflows need of the node.
#[derive(Debug, Default)]
pub struct Flows {
    /// Held while the file is read and replaced.
    file: Mutex<()>,
    /// The workflows that this node carries out just now.
    running: Mutex<BTreeSet<String>>,
}

impl Flows {
    fn running(&self) -> MutexGuard<'_, BTreeSet<String>> {
        self.running.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The routes.
pub(crate) fn routes(router: OpenApiRouter<AppState>) -> OpenApiRouter<AppState> {
    const SEARCHED: [Method; 2] = [Method::GET, Method::POST];
    router
        .routes(documented(&[Method::POST], routes!(templates::create)))
        .routes(documented(
            &[Method::GET, Method::PUT, Method::DELETE],
            routes!(templates::get, templates::update, templates::delete),
        ))
        .routes(documented(&[Method::GET], routes!(templates::steps)))
        .routes(documented(&[Method::GET], routes!(templates::status)))
        .routes(documented(&[Method::POST], routes!(work::provision)))
        .routes(documented(&[Method::POST], routes!(work::deprovision)))
        .routes(documented(
            &SEARCHED,
            routes!(search::templates, search::templates_post),
        ))
        .routes(documented(
            &SEARCHED,
            routes!(search::states, search::states_post),
        ))
}

impl From<OpenSearchError> for Refusal {
    fn from(err: OpenSearchError) -> Self {
        Self::new(err.status().as_u16(), err.reason())
    }
}

impl From<Failed> for Refusal {
    fn from(failed: Failed) -> Self {
        Self::new(failed.status, failed.reason)
    }
}

/// The answer to a request that is refused.
fn refused(refusal: &Refusal, pretty: bool) -> Response {
    answer(refusal.status, &refusal.body(), pretty)
}

fn answer(status: u16, body: &Value, pretty: bool) -> Response {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut response = render::json(body, pretty).into_response();
    *response.status_mut() = status;
    response
}

/// Refuses a request while the cluster has no workflows.
fn check_on(node: &Node) -> Result<(), Refusal> {
    if node.settings.is_on(ENABLED) {
        return Ok(());
    }
    let reason =
        format!("This API is disabled. To enable it, update the setting [{ENABLED}] to true.");
    Err(Refusal::new(403, reason))
}

/// The number that the setting `name` has.
fn number(node: &Node, name: &str) -> usize {
    node.settings.value(name).parse().unwrap_or_default()
}

/// How long a request waits for the workflow, if it does.
fn waits(query: &Params) -> Result<Option<std::time::Duration>, OpenSearchError> {
    const NAME: &str = "wait_for_completion_timeout";
    params::time_value(query, NAME)?;
    Ok(params::last(query, NAME).and_then(params::duration))
}

/// The API of the cluster with the rights of one user.
#[derive(Clone)]
struct Asker {
    api: axum::Router,
    extensions: axum::http::Extensions,
}

impl Asker {
    fn new(state: &AppState, caller: Option<&Arc<Subject>>) -> Result<Self, Refusal> {
        let node = &state.node;
        let (api, extensions) = internal::as_subject(node, &node.api.get()?, caller)?;
        Ok(Self { api, extensions })
    }

    async fn ask(&self, request: &Request) -> Result<Value, Refusal> {
        let mut path = String::new();
        for part in &request.path {
            path.push('/');
            path += &encode(part);
        }
        for (at, (name, value)) in request.query.iter().enumerate() {
            path.push(if at == 0 { '?' } else { '&' });
            path += name;
            path.push('=');
            path += &encode(value);
        }
        self.send(request.method, &path, request.body.as_ref())
            .await
    }

    async fn send(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, Refusal> {
        let method = Method::from_bytes(method.as_bytes()).unwrap_or(Method::GET);
        let (api, extensions) = (self.api.clone(), self.extensions.clone());
        let answered = internal::send_with(api, method, path, body, extensions);
        Ok(answered.await?)
    }
}
