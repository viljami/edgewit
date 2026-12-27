//! The memory of agents (ADR 0353): containers with conversations, what was said in them, and the facts that a language model
//! found there, as `_plugins/_ml/memory_containers` of OpenSearch keeps them, in the same indices. What they are and what a
//! model is asked is `edgewit-agent-memory`; here is who may get at a container, and the requests to the node's own API that
//! read and write. The API is in [`api`], [`memories`] and [`find`]; [`add`] and [`learn`] are what an addition does, and
//! [`retention`] removes what has run out.

mod add;
pub mod api;
pub mod find;
mod learn;
pub mod memories;
pub mod retention;
pub mod sessions;

use std::sync::Arc;

use axum::{
    Router,
    body::Bytes,
    extract::{FromRequest, Path, Query, Request},
    http::{Extensions, Method, StatusCode, Uri},
    response::Response,
};
use edgewit_agent_memory::{
    CONTAINER, OWNER,
    access::{User, may_use, owns},
    config::Config,
    container, index,
    kind::Kind,
};
use edgewit_ml::Refusal;
use edgewit_security::Subject;
use serde_json::{Map, Value};
use utoipa_axum::{router::OpenApiRouter, routes};

use super::{ONE, Params, SEARCHED, checked, parse, settings};
use crate::{
    documented,
    error::OpenSearchError,
    internal::{self, Failed},
    node::Node,
    render,
    security::{Caller, audit::now_millis},
    sm_jobs::encode,
    state::AppState,
};

type Answer = Result<Response, Response>;

/// The routes.
pub(super) fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(documented(&[Method::POST], routes!(api::create)))
        .routes(documented(
            &SEARCHED,
            routes!(api::search, api::search_post),
        ))
        .routes(documented(
            &ONE,
            routes!(api::get, api::update, api::delete),
        ))
        .routes(documented(&[Method::POST], routes!(memories::add)))
        .routes(documented(&[Method::POST], routes!(sessions::create)))
        .routes(documented(
            &ONE,
            routes!(memories::get, memories::update, memories::delete),
        ))
        .routes(documented(
            &SEARCHED,
            routes!(memories::search, memories::search_post),
        ))
        .routes(documented(
            &[Method::POST],
            routes!(memories::delete_by_query),
        ))
        .routes(documented(
            &SEARCHED,
            routes!(find::semantic, find::semantic_post),
        ))
        .routes(documented(
            &SEARCHED,
            routes!(find::hybrid, find::hybrid_post),
        ))
        .routes(documented(&[Method::POST], routes!(retention::execute)))
        .routes(documented(&[Method::POST], routes!(retention::dry_run_all)))
        .routes(documented(&[Method::POST], routes!(retention::dry_run)))
}

/// A request.
pub struct Ask {
    state: AppState,
    caller: Option<Arc<Subject>>,
    /// The parts of the path that say what it is about.
    path: Map<String, Value>,
    uri: Uri,
    query: Params,
    body: Bytes,
}

impl FromRequest<AppState> for Ask {
    type Rejection = Response;

    async fn from_request(mut request: Request, state: &AppState) -> Result<Self, Response> {
        use axum::RequestExt as _;
        let Path(path) = request
            .extract_parts::<Path<Map<String, Value>>>()
            .await
            .map_err(axum::response::IntoResponse::into_response)?;
        let Query(query) = request
            .extract_parts::<Query<Params>>()
            .await
            .map_err(axum::response::IntoResponse::into_response)?;
        let caller = request.extensions().get::<Caller>().cloned();
        let uri = request.uri().clone();
        let body = Bytes::from_request(request, state).await;
        Ok(Self {
            state: state.clone(),
            caller: caller.map(|caller| caller.0),
            path,
            uri,
            query,
            body: body.map_err(axum::response::IntoResponse::into_response)?,
        })
    }
}

impl Ask {
    /// The part `name` of the path.
    fn part(&self, name: &str) -> &str {
        self.path[name].as_str().unwrap_or_default()
    }

    /// The kind of memories in the path.
    fn kind(&self) -> Result<Kind, OpenSearchError> {
        Ok(Kind::parse(self.part("type"))?)
    }

    /// The body, which cannot be empty: `missing` says why.
    fn read(&self, missing: &str) -> Result<Value, OpenSearchError> {
        if self.body.is_empty() {
            return Err(OpenSearchError::illegal_argument(missing));
        }
        parse(&self.body, missing)
    }

    /// What the sender may do with containers, and whether the answer is to be pretty. `known` are the parameters that the
    /// request can have.
    fn open(&self, known: &[&str]) -> Result<(Containers, bool), Response> {
        let pretty = checked(&self.uri, &self.query, known)?;
        let node = Arc::clone(&self.state.node);
        Ok((Containers::of(node, self.caller.clone())?, pretty))
    }
}

/// Eight characters that nobody can guess.
fn random() -> String {
    let id = edgewit_core::id::uuid().unwrap_or_default();
    id.chars().take(8).collect()
}

/// The containers that somebody may get at.
#[derive(Clone)]
pub(crate) struct Containers {
    node: Arc<Node>,
    /// The API of the node, which asks nobody to sign in.
    api: Router,
    /// That API with the rights of the caller, and what a request to it needs.
    own: (Router, Extensions),
    /// Who asks, when security is on.
    user: Option<User>,
}

/// A container that somebody may use.
#[derive(Debug, Clone)]
struct Opened {
    id: String,
    document: Value,
    config: Config,
}

impl Containers {
    /// Those of `caller`, or all of them with security off.
    ///
    /// # Errors
    ///
    /// The cluster has none, or the node starts or stops just now.
    fn of(node: Arc<Node>, caller: Option<Arc<Subject>>) -> Result<Self, OpenSearchError> {
        if !node.settings.is_on(settings::AGENT_MEMORY) {
            let reason = format!(
                "The Agentic Memory APIs are not enabled. To enable, please update the setting {}",
                settings::AGENT_MEMORY
            );
            return Err(Refusal::status(403, reason).into());
        }
        let api = node.api.get()?;
        let own = internal::as_subject(&node, &api, caller.as_ref())?;
        let user = caller.map(|caller| User {
            name: caller.user.name.clone(),
            backend_roles: caller.user.backend_roles.clone(),
            roles: caller.roles().iter().cloned().collect(),
        });
        Ok(Self {
            api: internal::with_neural(&node, api),
            node,
            own,
            user,
        })
    }

    /// All of them, for the node itself.
    fn of_node(node: &Arc<Node>) -> Result<Self, Failed> {
        let api = internal::with_neural(node, node.api.get()?);
        Ok(Self {
            node: Arc::clone(node),
            own: (api.clone(), Extensions::new()),
            api,
            user: None,
        })
    }

    /// Whose memories the caller writes, with security on.
    fn owner(&self) -> Option<&str> {
        self.user.as_ref().map(|user| user.name.as_str())
    }

    /// Asks the API of the node: the node itself, or with the rights of the caller. The answer with its status.
    async fn answer(
        &self,
        by_node: bool,
        (method, path): (Method, &str),
        body: Option<&Value>,
    ) -> Result<(StatusCode, Value), Failed> {
        let (api, extensions) = if by_node {
            (self.api.clone(), Extensions::new())
        } else {
            self.own.clone()
        };
        internal::answer_with(api, method, path, body, extensions).await
    }

    /// The answer, unless the request fails.
    async fn ask(
        &self,
        by_node: bool,
        request: (Method, &str),
        body: Option<&Value>,
    ) -> Result<Value, Failed> {
        let (status, answer) = self.answer(by_node, request, body).await?;
        if status.is_success() {
            return Ok(answer);
        }
        let reason = answer["error"]["reason"].as_str();
        Err(Failed {
            status: status.as_u16(),
            reason: reason.unwrap_or("the request failed").to_owned(),
        })
    }

    /// The document `id` of `index`, if both are there.
    async fn document(
        &self,
        by_node: bool,
        index: &str,
        id: &str,
    ) -> Result<Option<Value>, Failed> {
        let path = format!("/{index}/_doc/{}", encode(id));
        match self.ask(by_node, (Method::GET, &path), None).await {
            Ok(mut found) => Ok(Some(found["_source"].take())),
            Err(failed) if failed.status == 404 => Ok(None),
            Err(failed) => Err(failed),
        }
    }

    /// The document of the container `id`.
    async fn found(&self, id: &str) -> Result<Option<Value>, Failed> {
        self.document(true, index::CONTAINERS, id).await
    }

    /// The container `id`; `refused` says what the caller may not do if it is not for them.
    async fn container(&self, id: &str, refused: &str) -> Result<Opened, OpenSearchError> {
        let found = self.found(id).await?;
        let document = found.ok_or_else(|| Refusal::status(404, "Memory container not found"))?;
        if !may_use(self.user.as_ref(), &document) {
            return Err(Refusal::status(403, refused).into());
        }
        Ok(Opened {
            id: id.to_owned(),
            config: container::config(&document)?,
            document,
        })
    }

    /// The memory `id` of `kind` in `container`, which may only be the caller's own, and its index. `refused` says what they
    /// may not do.
    async fn memory(
        &self,
        container: &Opened,
        (kind, id): (Kind, &str),
        refused: &str,
    ) -> Result<(String, Value), OpenSearchError> {
        let index = container.config.index(kind);
        let index = index.ok_or_else(|| Refusal::status(404, "Memory index not found"))?;
        let found = self
            .document(container.config.system, &index, id)
            .await?
            .filter(|found| found[CONTAINER].as_str() == Some(&container.id));
        let found = found.ok_or_else(|| Refusal::status(404, "Memory not found"))?;
        if !owns(self.user.as_ref(), &found[OWNER]) {
            return Err(Refusal::status(403, refused).into());
        }
        Ok((index, found))
    }

    /// Makes the index `name` as `body` describes it, unless it is there.
    async fn prepare(&self, by_node: bool, name: &str, body: &Value) -> Result<(), Failed> {
        let path = format!("/{name}");
        if self.ask(by_node, (Method::HEAD, &path), None).await.is_ok() {
            return Ok(());
        }
        match self.ask(by_node, (Method::PUT, &path), Some(body)).await {
            // Somebody else was faster.
            Err(failed) if !failed.reason.contains("already exists") => Err(failed),
            _ => Ok(()),
        }
    }

    /// Makes the indices of a container that works as `config` says, those that are missing.
    async fn prepare_all(&self, config: &Config) -> Result<(), Failed> {
        let replicas = internal::replicas(self.api.clone()).await;
        for kind in Kind::ALL {
            let Some(name) = config.index(kind) else {
                continue;
            };
            if kind == Kind::LongTerm
                && let Some(pipeline) = index::pipeline(config)
            {
                let path = format!("/_ingest/pipeline/{}", index::pipeline_name(&name));
                self.ask(config.system, (Method::PUT, &path), Some(&pipeline))
                    .await?;
            }
            let body = index::body(config, kind, replicas);
            self.prepare(config.system, &name, &body).await?;
        }
        Ok(())
    }

    /// Whether an index for the facts of `config` is there already. It has to be for the same model.
    async fn shares(&self, config: &Config) -> Result<bool, OpenSearchError> {
        let Some(name) = config.index(Kind::LongTerm) else {
            return Ok(false);
        };
        let path = format!("/{name}/_mapping");
        let mapping = self.ask(config.system, (Method::GET, &path), None).await;
        let mapping = match mapping {
            Err(failed) if failed.status == 404 => return Ok(false),
            mapping => mapping?,
        };
        let pipeline = index::pipeline_name(&name);
        let path = format!("/_ingest/pipeline/{pipeline}");
        let found = self.ask(config.system, (Method::GET, &path), None).await;
        let found = found.ok();
        let found = found.as_ref().and_then(|found| found.get(&pipeline));
        let fields = &mapping[&name]["mappings"]["properties"];
        index::check_shared(config, &name, fields, found)?;
        Ok(true)
    }
}

/// The time now.
fn now() -> i64 {
    now_millis()
}

/// The answer of another API as the answer of this one, whether it failed or not.
fn relayed((status, answer): (StatusCode, Value), pretty: bool) -> Response {
    let mut response = render::json(&answer, pretty);
    *response.status_mut() = status;
    response
}
