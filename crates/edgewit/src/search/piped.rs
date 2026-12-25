//! The search pipeline of a `_search`, or of a search in a `_msearch` (ADR 0228): the one that the URL or the body names,
//! the one in the body, or else the default of the indices. It changes the body before any node reads it, and the answer
//! before it is sent.

use axum::body::Bytes;
use edgewit_core::{
    engine::Engine,
    error::IndexError,
    ingest::java,
    search::request::{self, SearchRequest},
    search_pipeline::{AD_HOC, NONE, Pipeline, State},
};
use serde_json::{Map, Value};

use crate::error::OpenSearchError;

const KEY: &str = "search_pipeline";

/// The pipeline of a search, and what it keeps of the request for the answer.
pub(crate) struct Piped {
    pipeline: Pipeline,
    state: State,
}

/// A search as it was sent.
pub(crate) struct Asked<'a> {
    /// The pipeline that its URL names.
    pub named: Option<&'a str>,
    /// What [`take`] found in its body.
    pub own: Option<Value>,
    /// Its indices; `None` when the request names none, which leaves out their default.
    pub index: Option<&'a str>,
}

impl Piped {
    /// The pipeline that `asked` runs, with the search `parsed` and its `body` as the pipeline leaves them.
    ///
    /// # Errors
    ///
    /// A pipeline that is not there, a processor that fails, and a search that is none after them.
    pub(crate) fn prepare(
        engine: &Engine,
        asked: Asked<'_>,
        parsed: SearchRequest,
        body: Bytes,
    ) -> Result<(Option<Self>, SearchRequest, Bytes), OpenSearchError> {
        let pipeline = match (asked.named, asked.own) {
            (Some(_), Some(Value::Object(_))) => return Err(both()),
            (None, Some(inline @ Value::Object(_))) => Some(Pipeline::parse(AD_HOC, &inline)?),
            (named, own) => {
                let name = named.map(str::to_owned);
                let name = name.or_else(|| own.as_ref().map(java::to_string));
                let given = |index| engine.catalog().default_search_pipeline(index);
                let name = name.or_else(|| asked.index.and_then(given));
                name.filter(|name| name != NONE)
                    .map(|name| engine.search_pipelines().pipeline(&name))
                    .transpose()?
            }
        };
        let Some(pipeline) = pipeline else {
            return Ok((None, parsed, body));
        };
        let mut changed = serde_json::from_slice::<Map<String, Value>>(&body).unwrap_or_default();
        let mut state = State::new();
        pipeline.before(&mut changed, &mut state)?;
        let body = Bytes::from(Value::Object(changed).to_string());
        let parsed = parse(&body)?;
        Ok((Some(Self { pipeline, state }), parsed, body))
    }

    /// Changes `answer`, that of the search.
    ///
    /// # Errors
    ///
    /// A processor that fails.
    pub(crate) fn finish(&self, answer: &mut Value) -> Result<(), OpenSearchError> {
        Ok(self.pipeline.after(answer, &self.state)?)
    }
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

/// What `body` has as its `search_pipeline`, and the rest of it. A value that OpenSearch's parser refuses stays there.
pub(crate) fn take(body: Bytes) -> (Option<Value>, Bytes) {
    if !body.windows(KEY.len()).any(|part| part == KEY.as_bytes()) {
        return (None, body);
    }
    let Ok(mut fields) = serde_json::from_slice::<Map<String, Value>>(&body) else {
        return (None, body);
    };
    match fields.remove(KEY) {
        None | Some(Value::Null | Value::Array(_)) => (None, body),
        Some(own) => (Some(own), Value::Object(fields).to_string().into()),
    }
}

fn both() -> OpenSearchError {
    OpenSearchError::illegal_argument(
        "Both named and inline search pipeline were specified. Please only specify one or the other.",
    )
}

#[cfg(test)]
mod tests;
