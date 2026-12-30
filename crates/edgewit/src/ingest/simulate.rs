//! `POST|GET /_ingest/pipeline/{id}/_simulate` and `/_ingest/pipeline/_simulate`: runs a stored pipeline, or one in
//! the body, on the body's `docs` and shows the documents it gives, or with `verbose` each processor's result.
//! <https://docs.opensearch.org/3.10/api-reference/ingest-apis/simulate-ingest/>

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::{Path, Query, State},
    http::Uri,
    response::Response,
};
use edgewit_core::{
    engine::Engine,
    error::IndexError,
    ingest::{
        self,
        counts::Ended,
        document::Document,
        java, limit,
        models::Models,
        processor::{Env, Flow, Status, Trace},
    },
};
use serde_json::{Map, Value, json};

use super::{
    Ingest,
    apply::{ROUNDS, too_many_rounds},
    models::Indices,
};
use crate::{error::OpenSearchError, indices::blocking, params, render};

const PARAMS: &[&str] = &["verbose"];

/// The id `_ingest.pipeline` shows for a pipeline given in the body.
const INLINE: &str = "_simulate_pipeline";

type Params = Query<Vec<(String, String)>>;

/// Handles `POST /_ingest/pipeline/{id}/_simulate`.
///
/// # Errors
///
/// 400 for a missing pipeline or a refused body.
#[utoipa::path(
    method(post, get),
    path = "/_ingest/pipeline/{id}/_simulate",
    params(("id" = String, Path, description = "The stored pipeline to run.")),
    responses((status = 200, description = "`docs`: each document after the pipeline, or its error."))
)]
pub async fn stored(
    ingest: Ingest,
    State(engine): State<Arc<Engine>>,
    Path(id): Path<String>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    run((ingest, engine), Some(id), &uri, &query, body).await
}

/// Handles `POST /_ingest/pipeline/_simulate`: the body's `pipeline` runs.
///
/// # Errors
///
/// 400 for a refused body.
#[utoipa::path(
    method(post, get),
    path = "/_ingest/pipeline/_simulate",
    responses((status = 200, description = "`docs`: each document after the pipeline, or its error."))
)]
pub async fn inline(
    ingest: Ingest,
    State(engine): State<Arc<Engine>>,
    uri: Uri,
    Query(query): Params,
    body: Bytes,
) -> Result<Response, Response> {
    run((ingest, engine), None, &uri, &query, body).await
}

async fn run(
    (ingest, engine): (Ingest, Arc<Engine>),
    id: Option<String>,
    uri: &Uri,
    query: &[(String, String)],
    body: Bytes,
) -> Result<Response, Response> {
    params::check(uri, query, PARAMS)?;
    let pretty = render::is_pretty(query)?;
    let verbose = params::boolean(query, "verbose")?.unwrap_or(false);
    let answer =
        blocking(move || simulate(&ingest, &engine, id.as_deref(), &body, verbose)).await?;
    Ok(render::json(&answer, pretty))
}

/// The `_simulate` answer for `body`.
fn simulate(
    ingest: &Ingest,
    engine: &Engine,
    id: Option<&str>,
    body: &[u8],
    verbose: bool,
) -> Result<Value, IndexError> {
    let body = super::body(body)?;
    let (id, pipeline) = if let Some(id) = id {
        let pipeline = ingest.pipelines.pipeline(id)?.ok_or_else(|| {
            IndexError::illegal_argument(format!("pipeline [{id}] does not exist"))
        })?;
        (id.to_owned(), pipeline)
    } else {
        let config = body.get("pipeline").ok_or_else(|| missing("pipeline"))?;
        let pipeline = ingest.pipelines.parse(INLINE, config)?;
        limit::check(&pipeline)?;
        (INLINE.to_owned(), Arc::new(pipeline))
    };
    let docs = match body.get("docs") {
        Some(Value::Array(docs)) if docs.is_empty() => {
            return Err(IndexError::illegal_argument(
                "must specify at least one document in [docs]",
            ));
        }
        Some(Value::Array(docs)) => docs,
        Some(other) => {
            return Err(IndexError::parse(format!(
                "[docs] property isn't a list, but of type [{}]",
                java::type_name(other)
            ))
            .with_metadata("property_name", "docs"));
        }
        None => return Err(missing("docs")),
    };
    let indices = Indices(engine);
    let lookup = |stored: &str| ingest.pipelines.pipeline(stored).ok().flatten();
    let mut results = Vec::with_capacity(docs.len());
    let mut models = Models::default();
    for doc in docs {
        let given = document(doc)?;
        let mut rounds = 0;
        // Again each time that models were asked, with their answers.
        let (doc, outcome, trace) = loop {
            let mut doc = given.clone();
            let mut used = Vec::new();
            let mut ended = Vec::new();
            let mut env = Env {
                used: Some(&mut used),
                ended: Some(&mut ended),
                trace: verbose.then(Vec::new),
                models: Some(&mut models),
                target: Some(&indices),
                ..Env::new(&lookup)
            };
            let outcome = pipeline.run(&id, &mut doc, &mut env);
            let trace = env.trace;
            let aborted = env.aborted;
            if !models.take_wait() {
                ingest.models.count(&used);
                ended.into_iter().for_each(Ended::count);
                if let Some(error) = aborted {
                    return Err(error);
                }
                break (doc, outcome, trace);
            }
            if rounds == ROUNDS {
                break (doc, Err(too_many_rounds()), None);
            }
            rounds += 1;
            ingest.models.ask(&mut models, ingest.caller.as_deref());
        };
        if let Some(trace) = trace {
            let steps: Vec<Value> = trace.iter().map(step).collect();
            results.push(json!({"processor_results": steps}));
            continue;
        }
        let shown = |doc: &Document| json!({"doc": render_doc(doc)});
        match outcome {
            Ok(Flow::Continue) => results.push(shown(&doc)),
            Ok(Flow::Drop) => results.push(Value::Null),
            // An entry for each document that this one becomes.
            Ok(Flow::Split(parts)) => results.extend(parts.iter().map(shown)),
            Err(error) => results.push(json!({"error": error_body(error)})),
        }
    }
    Ok(json!({"docs": results}))
}

/// A document of the body's `docs`: `_source`, and `_index`, `_id` and `_routing`.
fn document(doc: &Value) -> Result<Document, IndexError> {
    let source = match doc.get("_source") {
        Some(Value::Object(source)) => source.clone(),
        Some(other) => {
            return Err(IndexError::parse(format!(
                "[_source] property isn't a map, but of type [{}]",
                java::type_name(other)
            ))
            .with_metadata("property_name", "_source"));
        }
        None => return Err(missing("_source")),
    };
    let text = |key: &str, default: Option<&str>| {
        doc.get(key)
            .filter(|value| !value.is_null())
            .map(java::to_string)
            .or_else(|| default.map(str::to_owned))
    };
    Ok(Document::new(
        source,
        &[
            ("_index", text("_index", Some("_index"))),
            ("_id", text("_id", Some("_id"))),
            ("_routing", text("_routing", None)),
        ],
        ingest::timestamp(),
    ))
}

/// A document as `_simulate` shows it: its metadata, `_source` and `_ingest`.
fn render_doc(doc: &Document) -> Value {
    let mut out = Map::new();
    let mut source = Map::new();
    for (key, value) in doc.ctx() {
        let known = ingest::document::METADATA.iter();
        let mut known = known.chain(&ingest::document::VERSIONS);
        if known.any(|name| name == key) {
            // Metadata is text, and none is left out.
            if !value.is_null() {
                out.insert(key.clone(), java::to_string(value).into());
            }
        } else {
            source.insert(key.clone(), value.clone());
        }
    }
    out.insert("_source".into(), Value::Object(source));
    out.insert("_ingest".into(), Value::Object(doc.ingest().clone()));
    Value::Object(out)
}

/// One processor's result in a verbose `_simulate`.
fn step(trace: &Trace) -> Value {
    let mut out = Map::new();
    out.insert("processor_type".into(), trace.kind.clone().into());
    let status = match &trace.status {
        Status::Success => "success",
        Status::Error(error) => {
            out.insert("error".into(), error_body(error.clone()));
            "error"
        }
        Status::ErrorIgnored(error) => {
            out.insert(
                "ignored_error".into(),
                json!({"error": error_body(error.clone())}),
            );
            "error_ignored"
        }
        Status::Dropped => "dropped",
        Status::Skipped => "skipped",
    };
    out.insert("status".into(), status.into());
    if let Some((condition, held)) = &trace.condition {
        let shown = json!({"condition": condition, "result": held});
        out.insert("if".into(), shown);
    }
    if let Some(tag) = &trace.tag {
        out.insert("tag".into(), tag.clone().into());
    }
    if let Some(description) = &trace.description {
        out.insert("description".into(), description.clone().into());
    }
    if let Some(doc) = &trace.doc {
        out.insert("doc".into(), render_doc(doc));
    }
    Value::Object(out)
}

/// An error as OpenSearch shows it inside a `_simulate` answer: `root_cause`, `type` and `reason`.
fn error_body(error: IndexError) -> Value {
    let mut body = OpenSearchError::from(error).body();
    body["error"].take()
}

fn missing(name: &str) -> IndexError {
    IndexError::parse(format!("[{name}] required property is missing"))
        .with_metadata("property_name", name)
}

#[cfg(test)]
mod tests;
