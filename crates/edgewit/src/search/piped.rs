//! The search pipeline of a `_search`, or of a search in a `_msearch` (ADR 0228): the one that the URL or the body names,
//! the one in the body, or else the default of the indices. It changes the body before any node reads it, and the answer
//! before it is sent.

use std::{borrow::Cow, collections::HashMap};

use axum::body::Bytes;
use edgewit_core::{
    engine::Engine,
    error::IndexError,
    ingest::{java, models::Models},
    search::{
        hybrid,
        ltr::logging,
        request::{self, SearchRequest, Verbose},
        template_query,
    },
    search_pipeline::{AD_HOC, Context, NONE, Pipeline, State, Watch},
};
use edgewit_neural_stats::usage::{self, Usage};
use edgewit_security::Subject;
use serde_json::{Map, Value, value::RawValue};

use crate::{
    error::OpenSearchError,
    ml::asked,
    neural_queries,
    node::Node,
    nodes::neural_stats::Counter,
    security::{SEARCH, bodies::allow_on},
};

const KEY: &str = "search_pipeline";
const VERBOSE: &str = "verbose_pipeline";

/// The pipeline of a search, and what it keeps of the request for the answer.
pub(crate) struct Piped {
    pipeline: Pipeline,
    /// Whether the scores of a `hybrid` query are joined.
    is_hybrid: bool,
    state: State,
    /// The body of the search, as the pipeline left it.
    search: Map<String, Value>,
}

/// A search as it was sent.
pub(crate) struct Asked<'a> {
    /// The pipeline that its URL names.
    pub named: Option<&'a str>,
    /// What [`take`] found in its body.
    pub own: Option<Value>,
    /// Its indices; `None` when the request names none, which leaves out their default.
    pub index: Option<&'a str>,
    /// Its `routing`.
    pub routing: Option<String>,
}

impl Asked<'_> {
    /// The pipeline that runs, if any.
    ///
    /// # Errors
    ///
    /// A pipeline that is not there, or that is wrong.
    pub(crate) fn pipeline(self, engine: &Engine) -> Result<Option<Pipeline>, OpenSearchError> {
        match (self.named, self.own) {
            (Some(_), Some(Value::Object(_))) => Err(both()),
            (None, Some(inline @ Value::Object(_))) => {
                Ok(Some(engine.search_pipelines().parse(AD_HOC, &inline)?))
            }
            (named, own) => {
                let name = named.map(str::to_owned);
                let name = name.or_else(|| own.as_ref().map(java::to_string));
                let given = |index| engine.catalog().default_search_pipeline(index);
                let name = name.or_else(|| self.index.and_then(given));
                name.filter(|name| name != NONE)
                    .map(|name| engine.search_pipelines().pipeline(&name))
                    .transpose()
                    .map_err(OpenSearchError::from)
            }
        }
    }
}

impl Piped {
    /// The pipeline that `asked` runs, with the search `parsed` and its `body` as the pipeline leaves them. It asks models
    /// of `node` for `caller`.
    ///
    /// # Errors
    ///
    /// A pipeline that is not there, a processor that fails, and a search that is none after them.
    pub(crate) async fn prepare(
        (node, caller): (&Node, Option<&Subject>),
        engine: &Engine,
        mut asked: Asked<'_>,
        (mut parsed, body): (SearchRequest, Bytes),
    ) -> Result<(Option<Self>, SearchRequest, Bytes), OpenSearchError> {
        let routing = asked.routing.take();
        let Verbose(verbose) = parsed.verbose_pipeline;
        let index = asked.index;
        let own = asked.own.clone().filter(|_| verbose);
        let counter = Counter::of(node);
        let used = usage_of(&body);
        counter.add(&used);
        let pipeline = asked.pipeline(engine)?;
        let Some(pipeline) = pipeline else {
            if verbose {
                return Err(OpenSearchError::illegal_argument(
                    "The 'verbose pipeline' option requires a search pipeline to be defined.",
                ));
            }
            if has_template(&body) {
                parsed = parse(&body)?;
            }
            hybrid::give(&mut parsed, None)?;
            return Ok((None, parsed, body));
        };
        let mut changed = serde_json::from_slice::<Map<String, Value>>(&body).unwrap_or_default();
        if verbose {
            changed.insert(VERBOSE.to_owned(), true.into());
            changed.extend(own.map(|own| (KEY.to_owned(), own)));
        }
        let mut state = State::routed(routing, Watch::new(verbose));
        state.indices = index
            .into_iter()
            .flat_map(|names| names.split(','))
            .map(str::to_owned)
            .collect();
        let mut at = Some(0);
        while let Some(from) = at {
            let ran = pipeline.before(&mut changed, &mut state, from);
            counter.add(&std::mem::take(&mut state.used));
            at = ran?;
            if at.is_some() {
                asked::ask(node, &mut state.models, caller).await;
            }
        }
        // Other nodes may not know it.
        changed.remove(VERBOSE);
        changed.remove(KEY);
        if pipeline.asks_first() {
            let chosen = state.index.as_deref().or(index).unwrap_or_default();
            let by = (node, caller);
            changed = neural_queries::resolved(changed, &pipeline, (engine, chosen), by).await;
        }
        let search = changed.clone();
        // Only the pipeline reads the other parts, and other nodes may not know them.
        if let Some(Value::Object(parts)) = changed.get_mut("ext") {
            parts.retain(|name, _| name == logging::NAME);
        }
        let body = Bytes::from(Value::Object(changed).to_string());
        let mut parsed = parse(&body)?;
        hybrid::give(&mut parsed, pipeline.fusion.as_ref())?;
        let piped = Self {
            pipeline,
            is_hybrid: used.contains(&usage::HYBRID),
            state,
            search,
        };
        Ok((Some(piped), parsed, body))
    }

    /// The `routing` of the search, which a processor may have given it.
    pub(crate) fn routing(&self) -> Option<String> {
        self.state.routing.clone()
    }

    /// The index that an agent chose instead of those of the search, which `caller` may search.
    ///
    /// # Errors
    ///
    /// 403 when it may not.
    pub(crate) fn index(
        &self,
        engine: &Engine,
        caller: Option<&Subject>,
    ) -> Result<Option<String>, OpenSearchError> {
        let index = self.state.index.clone();
        if let (Some(index), Some(caller)) = (&index, caller) {
            allow_on(engine.catalog(), caller, SEARCH, [index.as_str()])?;
        }
        Ok(index)
    }

    /// Changes `answer`, that of the search of `caller`, with what models of `node` say to it.
    ///
    /// # Errors
    ///
    /// A processor that fails.
    pub(crate) async fn finish(
        &self,
        answer: &mut Value,
        (node, caller): (&Node, Option<&Subject>),
    ) -> Result<(), OpenSearchError> {
        let mut models = Models::default();
        // As in OpenSearch, there is nothing to join without a hit.
        let has_hits = answer["hits"]["hits"]
            .as_array()
            .is_some_and(|hits| !hits.is_empty());
        let mut used = Vec::new();
        if self.is_hybrid && has_hits {
            used.extend(&self.pipeline.fusing);
        }
        let mut watch = self.state.watch.after();
        let mut at = Some(0);
        while let Some(from) = at {
            let mut context = Context {
                state: &self.state,
                search: &self.search,
                models: &mut models,
                used: &mut used,
                watch: &mut watch,
            };
            let ran = self.pipeline.after(answer, &mut context, from);
            Counter::of(node).add(&std::mem::take(&mut used));
            at = ran?;
            if at.is_some() {
                asked::ask(node, &mut models, caller).await;
            }
        }
        if let Some(shown) = watch.shown() {
            answer["processor_results"] = shown;
        }
        Ok(())
    }
}

/// What the query of `body` is counted as when it is a `hybrid` or an `agentic` one.
fn usage_of(body: &[u8]) -> Vec<Usage> {
    /// The part of a search that matters here.
    #[derive(serde::Deserialize)]
    struct Search {
        query: Value,
    }

    if !names(body, b"\"hybrid\"") && !names(body, b"\"agentic\"") {
        return Vec::new();
    }
    let search = serde_json::from_slice::<Search>(body);
    search.map_or_else(|_| Vec::new(), |search| usage::whole(&search.query))
}

/// Whether `body` may have a `template` query.
fn has_template(body: &[u8]) -> bool {
    names(body, b"\"template\"")
}

/// Whether the text `key` stands in `body`.
fn names(body: &[u8], key: &[u8]) -> bool {
    body.windows(key.len()).any(|part| part == key)
}

/// Parses `body`, that of a `_search` that a pipeline may still change.
///
/// # Errors
///
/// Those of [`parse`], but for what is in a `template`.
pub(crate) fn first(body: &Bytes) -> Result<SearchRequest, IndexError> {
    if has_template(body) {
        return template_query::unread(|| parse(body));
    }
    parse(body)
}

/// Parses `body`, that of a `_search`.
///
/// # Errors
///
/// OpenSearch's 400 for a body that is no search.
pub(crate) fn parse(body: &Bytes) -> Result<SearchRequest, IndexError> {
    let node = request::body(body)?;
    request::search(node.as_ref(), None, None)
}

/// What `body` has as its `search_pipeline`, and the rest of it, where everything stays in its place: an error names the
/// line and the column. A value that OpenSearch's parser refuses stays there.
pub(crate) fn take(body: Bytes) -> (Option<Value>, Bytes) {
    match std::str::from_utf8(&body).ok().and_then(without) {
        Some((own, rest)) => (Some(own), rest.into()),
        None => (None, body),
    }
}

/// `body` with spaces for its `search_pipeline`, and what that was.
fn without(body: &str) -> Option<(Value, String)> {
    if !body.contains(KEY) {
        return None;
    }
    let fields: HashMap<Cow<'_, str>, &RawValue> = serde_json::from_str(body).ok()?;
    let given = fields.get(KEY)?.get();
    let own: Value = serde_json::from_str(given).ok()?;
    if matches!(own, Value::Null | Value::Array(_)) {
        return None;
    }
    let value = given.as_ptr().addr() - body.as_ptr().addr();
    let (mut start, mut end) = (body[..value].rfind('"')?, value + given.len());
    start = body[..start].rfind('"')?;
    // The comma after it goes too, or the one before the last field.
    let after = body[end..].trim_start();
    if after.starts_with(',') {
        end = body.len() - after.len() + 1;
    } else if let Some(before) = body[..start].trim_end().strip_suffix(',') {
        start = before.len();
    }
    let blank = |c: char| if c == '\n' { c } else { ' ' };
    let blanks: String = body[start..end].chars().map(blank).collect();
    Some((own, [&body[..start], &blanks, &body[end..]].concat()))
}

fn both() -> OpenSearchError {
    OpenSearchError::illegal_argument(
        "Both named and inline search pipeline were specified. Please only specify one or the other.",
    )
}

#[cfg(test)]
mod tests;
