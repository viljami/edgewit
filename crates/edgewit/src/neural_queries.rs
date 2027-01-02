//! `neural` and `neural_sparse` queries (ADR 0341, ADR 0344). The text of each goes to its model before the search runs, by a
//! `_predict` of its own that goes the way of any other, so only as far as the caller may use models. A `knn` query with the
//! vector then takes the place of a `neural` query, and a `neural_sparse` query gets its words. The search goes on with that,
//! or with why there is none.

mod asking;
mod clause;
mod fields;
mod mappings;

use std::sync::Arc;

use axum::{
    Router,
    body::{Bytes, to_bytes},
    extract::{Request, State},
    http::{Method, StatusCode, header, header::HeaderValue, request::Parts},
    middleware::{self, Next},
    response::{IntoResponse, Response},
};
use edgewit_core::{
    catalog::IndexMeta,
    engine::Engine,
    error::IndexError,
    ingest::models::{Models, Wish},
    restrict::restrict_meta,
    search::neural,
    search_pipeline::Pipeline,
};
use edgewit_neural_stats::usage::{self, Usage};
use edgewit_security::Subject;
use futures_util::{StreamExt as _, stream};
use serde_json::{Map, Value};
use tower::ServiceExt;

use self::{
    asking::Asking,
    clause::{Clause, Part, Which},
};
use crate::{
    error::OpenSearchError,
    indexed_shapes::{has_query, named_by, target},
    limits::is_too_large,
    ml::asked,
    node::Node,
    nodes::neural_stats::Counter,
    params,
    search::piped::Asked,
    security::restrictions::Reader,
    sent_on,
    sm_jobs::encode,
};

/// What a body has that this module changes: the names of the queries start with this.
const KEY: &[u8] = b"\"neural";

/// How many models one search asks at once.
const AT_ONCE: usize = 8;

/// What `_predict` says of a model that is not there. A query names the model too.
const NO_MODEL: &str = "Failed to find model";

/// What a model made for a query, or the type of the error, its reason and its status.
type Answer = Result<Value, (String, String, u16)>;

struct Context {
    router: Router,
    engine: Arc<Engine>,
    counter: Counter,
}

/// `router` behind this module. It goes outside users and roles, which check each call of a model.
pub fn layer(router: Router, engine: Arc<Engine>, counter: Counter) -> Router {
    let context = Arc::new(Context {
        router: router.clone(),
        engine,
        counter,
    });
    Router::new()
        .fallback_service(router)
        .layer(middleware::from_fn_with_state(context, take))
}

/// `router` with what `semantic` fields need, in mappings and in queries.
pub(crate) fn on_fields(router: Router, engine: &Arc<Engine>, node: &Arc<Node>) -> Router {
    fields::layer(router, Arc::clone(engine), Arc::clone(node))
}

async fn take(State(context): State<Arc<Context>>, request: Request, next: Next) -> Response {
    if !has_query(request.uri().path()) {
        return next.run(request).await;
    }
    let (mut parts, body) = request.into_parts();
    let body = match to_bytes(body, usize::MAX).await {
        Ok(body) => body,
        Err(error) if is_too_large(&error) => return StatusCode::PAYLOAD_TOO_LARGE.into_response(),
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    let text = match std::str::from_utf8(&body) {
        Ok(text) if body.windows(KEY.len()).any(|part| part == KEY) => text,
        _ => return next.run(Request::from_parts(parts, body.into())).await,
    };
    match context.rewritten(&parts, text).await {
        Ok(changed) => {
            parts.headers.remove(header::CONTENT_LENGTH);
            next.run(Request::from_parts(parts, changed.into())).await
        }
        Err(unauthorized) => unauthorized,
    }
}

/// The queries of one search that need a model, in the order in which [`neural::each`] finds them.
struct Search {
    body: Value,
    which: Which,
    found: Vec<Clause>,
}

impl Search {
    /// Those of `body` that are `which`. `None` for a search that has none, or a wrong one: the search itself refuses that.
    fn of(mut body: Value, which: Which) -> Option<Self> {
        let mut found = Vec::new();
        neural::each(&mut body, &mut |query| {
            found.push(Clause::read(query));
        });
        let found: Vec<_> = found.into_iter().collect::<Option<_>>()?;
        (!found.is_empty()).then_some(Self { body, which, found })
    }

    /// The pipeline of the search, which the request `named` or whose index is `index`.
    fn pipeline(
        &self,
        engine: &Engine,
        (named, index): (Option<&str>, &str),
    ) -> Result<Option<Pipeline>, OpenSearchError> {
        let own = self.body.get("search_pipeline").cloned();
        let asked = Asked {
            named,
            own: own.filter(|own| own.is_object() || own.is_string()),
            index: (!index.is_empty()).then_some(index),
            routing: None,
        };
        asked.pipeline(engine)
    }

    /// Makes of the queries on `semantic` fields of `metas`, the indices of the search, what they are there. Those that name
    /// no model get the one of the `pipeline` before that of their field.
    fn place(&mut self, metas: &[IndexMeta], pipeline: Option<&Pipeline>) {
        for clause in &mut self.found {
            let model = |field: &str| pipeline?.model_for(field).ok().flatten();
            clause.place(self.which, metas, model);
        }
    }

    /// Gives the queries without a model the one of the `pipeline`; whether every query is right then.
    fn complete(&mut self, pipeline: &Result<Option<&Pipeline>, OpenSearchError>) -> bool {
        for clause in &mut self.found {
            let Some(asking) = clause.plain() else {
                continue;
            };
            if let Some(field) = asking.without_model() {
                let given = match pipeline {
                    Ok(Some(pipeline)) => pipeline.model_for(field).map_err(Into::into),
                    Ok(None) => Ok(None),
                    // The search refuses it, as the pipeline of any other.
                    Err(_) => return false,
                };
                let given = given.and_then(|model| {
                    let is_given = model.is_some();
                    asking.set_model(model);
                    // The search itself does not know of a model that its pipeline gave, so it would not refuse this.
                    let checked = asking.check().map_err(OpenSearchError::from);
                    if is_given { checked } else { Ok(()) }
                });
                if let Err(refused) = given {
                    clause.parts = Err(refused);
                    continue;
                }
            }
            if asking.check().is_err() {
                return false;
            }
        }
        true
    }

    /// Its questions.
    fn askings(&self) -> impl Iterator<Item = &Asking> {
        let parts = self.found.iter().flat_map(|clause| &clause.parts);
        parts.flatten().map(|part| &part.asking)
    }

    /// What the models are asked: each text once, however many queries have it.
    fn asked(&self) -> Vec<Asking> {
        let mut asked: Vec<Asking> = Vec::new();
        for asking in self.askings() {
            if asking.model().is_some() && !asked.iter().any(|other| other.is_same(asking)) {
                asked.push(asking.clone());
            }
        }
        asked
    }

    /// Whether there is nothing to change.
    fn stays(&self) -> bool {
        let mut parts = self.found.iter().map(|clause| &clause.parts);
        parts.all(|parts| {
            let parts = parts.as_ref().map(Vec::as_slice);
            parts.is_ok_and(|parts| parts.iter().all(Part::stays))
        })
    }

    /// What its queries are counted as when they are read.
    fn usage(&self) -> Vec<Usage> {
        self.askings().map(Asking::usage).collect()
    }

    /// What the queries are counted as that get what they need out of `answers`, those of the models to `asked`.
    fn answers_used(&self, asked: &[Asking], answers: &[Answer]) -> Vec<Usage> {
        let plain = self.found.iter().flat_map(|clause| {
            let parts = clause.parts.iter().flatten();
            parts.filter(|part| part.is_plain())
        });
        let answered = plain.filter(|part| {
            let asking = &part.asking;
            let at = asked.iter().position(|other| other.is_same(asking));
            asking.usage() == usage::NEURAL && at.is_some_and(|at| answers[at].is_ok())
        });
        let vectors = answered.map(|_| usage::NEURAL_VECTOR);
        vectors
            .chain(self.found.iter().flat_map(Clause::usage))
            .collect()
    }

    /// The search with `answers`, those of the models to `asked`.
    fn answered(mut self, asked: &[Asking], answers: &[Answer]) -> Value {
        let mut found = self.found.iter();
        let answer = |asking: &Asking| {
            let at = asked.iter().position(|other| other.is_same(asking))?;
            answers.get(at)
        };
        neural::each(&mut self.body, &mut |query| {
            if let Some(clause) = found.next() {
                clause.write(query, answer);
            }
        });
        self.body
    }
}

/// `text`, the body of the request of `parts`, with each search of it as `search` leaves it: a function of its body and its
/// indices, which gives `None` for one that stays as it is.
///
/// # Errors
///
/// Those of `search`.
async fn each_search<F>(
    (parts, text): (&Parts, &str),
    mut search: impl FnMut(Value, String) -> F,
) -> Result<String, Response>
where
    F: Future<Output = Result<Option<String>, Response>>,
{
    let of_all = target(parts.uri.path());
    let read = |text: &str| serde_json::from_str::<Value>(text).ok();
    if !parts.uri.path().ends_with("/_msearch") {
        let changed = match read(text) {
            Some(body) => search(body, of_all).await?,
            None => None,
        };
        return Ok(changed.unwrap_or_else(|| text.to_owned()));
    }
    let mut lines: Vec<String> = Vec::new();
    for (at, line) in text.split('\n').enumerate() {
        let mut changed = None;
        if at % 2 == 1
            && let Some(body) = read(line)
        {
            // The line before a search names its indices.
            let index = named_by(&lines[at - 1]).unwrap_or_else(|| of_all.clone());
            changed = search(body, index).await?;
        }
        lines.push(changed.unwrap_or_else(|| line.to_owned()));
    }
    Ok(lines.join("\n"))
}

/// The indices of a search in `index`; none when one is in another cluster, whose fields nobody here knows.
fn metas(engine: &Engine, index: &str) -> Vec<IndexMeta> {
    if index.contains(':') {
        return Vec::new();
    }
    let index = if index.is_empty() { "_all" } else { index };
    let catalog = engine.catalog();
    // The search itself refuses, or passes over, what is not there.
    let names = catalog.resolve(index).unwrap_or_else(|_| {
        let parts = index.split(',').filter(|part| !part.starts_with('-'));
        parts
            .filter_map(|part| catalog.resolve(part).ok())
            .flatten()
            .collect()
    });
    let metas = names.iter().filter_map(|name| catalog.get(name));
    metas.filter(|meta| !meta.closed).collect()
}

impl Context {
    /// `text`, the body of the request of `parts`, with the answers of the models; the answer to a caller who is not known.
    async fn rewritten(&self, parts: &Parts, text: &str) -> Result<String, Response> {
        let query = sent_on::query(&parts.uri);
        let named = params::last(&query, "search_pipeline");
        let search = |body, index| self.search(parts, body, (named, index));
        each_search((parts, text), search).await
    }

    /// The search `body` with the answers of the models; `None` when it stays as it is.
    async fn search(
        &self,
        parts: &Parts,
        body: Value,
        (named, index): (Option<&str>, String),
    ) -> Result<Option<String>, Response> {
        let Some(mut search) = Search::of(body, Which::Plain) else {
            return Ok(None);
        };
        self.counter.add(&search.usage());
        let pipeline = search.pipeline(&self.engine, (named, &index));
        let pipeline = pipeline.as_ref().map(Option::as_ref).map_err(Clone::clone);
        // What the queries are is known only when that has run: see [`resolved`].
        let is_later = matches!(pipeline, Ok(Some(pipeline)) if pipeline.asks_first());
        search.place(&metas(&self.engine, &index), None);
        let numbered = search.askings().filter(|asking| asking.is_by_number());
        self.counter
            .add(&numbered.map(|_| usage::SEISMIC).collect::<Vec<_>>());
        if is_later || !search.complete(&pipeline) || search.stays() {
            return Ok(None);
        }
        let asked = search.asked();
        let answers = asked
            .iter()
            .map(|asking| said(self.router.clone(), parts, asking));
        let answers: Vec<_> = answers.collect();
        let answers: Vec<_> = stream::iter(answers).buffered(AT_ONCE).collect().await;
        let answers = answers.into_iter().collect::<Result<Vec<Answer>, _>>()?;
        self.counter.add(&search.answers_used(&asked, &answers));
        Ok(Some(search.answered(&asked, &answers).to_string()))
    }
}

/// `search` of `index` with what models of `node` say to its queries that are `which`; `None` when it stays as it is.
async fn answered_here(
    mut search: Search,
    (engine, index): (&Engine, &str),
    pipeline: Option<&Pipeline>,
    (node, caller): (&Node, Option<&Subject>),
) -> Option<Value> {
    let mut metas = metas(engine, index);
    if let Some(caller) = caller.filter(|caller| caller.privileges.restricts()) {
        let reader = Reader::of(Arc::new(caller.clone()));
        // The search itself is refused when they cannot be read.
        let restrictions = reader.restrictions(metas.iter()).ok()?;
        let restricted = metas.into_iter();
        metas = restricted
            .map(|meta| restrict_meta(meta, &restrictions))
            .collect();
    }
    search.place(&metas, pipeline);
    if !search.complete(&Ok(pipeline)) || search.stays() {
        return None;
    }
    let asked = search.asked();
    let mut models = Models::default();
    for asking in &asked {
        // Nothing is known yet: this only says what to ask.
        let _ = known(&mut models, asking);
    }
    asked::ask(node, &mut models, caller).await;
    let answers = asked.iter().map(|asking| known(&mut models, asking));
    let answers: Vec<_> = answers.collect();
    Counter::of(node).add(&search.answers_used(&asked, &answers));
    Some(search.answered(&asked, &answers))
}

/// `search` of `index` with what models of `node` say to its queries, for a search that its `pipeline` made with the help of a
/// model.
pub(crate) async fn resolved(
    search: Map<String, Value>,
    pipeline: &Pipeline,
    (engine, index): (&Engine, &str),
    by: (&Node, Option<&Subject>),
) -> Map<String, Value> {
    let Some(read) = Search::of(Value::Object(search.clone()), Which::All) else {
        return search;
    };
    match answered_here(read, (engine, index), Some(pipeline), by).await {
        Some(Value::Object(search)) => search,
        _ => search,
    }
}

/// What `models` know of the answer to `asking`, whose model is asked if they do not.
fn known(models: &mut Models, asking: &Asking) -> Answer {
    let (algorithm, body) = asking.call();
    let wish = Wish::Answer(algorithm.to_owned());
    let model = asking.model().unwrap_or_default();
    let answer = models.answers(model, wish, &[&body.to_string()], 1);
    match answer {
        Ok(answers) => {
            let answer = answers.and_then(|answers| answers.into_iter().next());
            asking.found(&mut answer.unwrap_or_default())
        }
        Err(refused) => Err(said_of(refused)),
    }
}

/// The type of `refused`, its reason and its status.
fn said_of(refused: IndexError) -> (String, String, u16) {
    let refused = OpenSearchError::from(refused);
    let (kind, reason) = refused.said();
    (
        kind.to_owned(),
        reason.to_owned(),
        refused.status().as_u16(),
    )
}

/// The call of the model of `asking`, as the caller of `parts`.
fn call(parts: &Parts, asking: &Asking) -> Request {
    let (algorithm, body) = asking.call();
    let model = encode(asking.model().unwrap_or_default());
    let uri = format!("/_plugins/_ml/_predict/{algorithm}/{model}");
    let mut parts = parts.clone();
    parts.method = Method::POST;
    parts.headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    sent_on::request(parts, &uri, Bytes::from(body.to_string()))
}

/// What its model answers to `asking`; the answer to a caller who is not known.
async fn said(router: Router, parts: &Parts, asking: &Asking) -> Result<Answer, Response> {
    let answer = match router.oneshot(call(parts, asking)).await {
        Ok(answer) => answer,
        Err(never) => match never {},
    };
    let (parts, body) = answer.into_parts();
    let body = to_bytes(body, usize::MAX).await.unwrap_or_default();
    let mut answer: Value = serde_json::from_slice(&body).unwrap_or_default();
    let error = &answer["error"];
    let part = |name: &str| error[name].as_str().unwrap_or_default();
    // The server of a model may answer 401 too, which is no word on the caller.
    if parts.status == StatusCode::UNAUTHORIZED && part("type") != "status_exception" {
        return Err(Response::from_parts(parts, body.into()));
    }
    if !error.is_null() {
        let mut reason = part("reason").to_owned();
        if parts.status == StatusCode::NOT_FOUND && reason == NO_MODEL {
            let model = asking.model().unwrap_or_default();
            reason = format!("{NO_MODEL} with the provided model id: {model}");
        }
        return Ok(Err((
            part("type").to_owned(),
            reason,
            parts.status.as_u16(),
        )));
    }
    Ok(asking.found(&mut answer))
}

#[cfg(test)]
mod tests;
