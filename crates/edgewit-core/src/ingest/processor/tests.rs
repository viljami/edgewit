//! Processors run as OpenSearch runs them; the helpers here serve every processor's tests.

use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::{Env, Flow, Status, parse_list, run_all};
use crate::ingest::{Pipeline, document::Document, geo::Databases};

/// A document of index `logs` with id `1` and `source`.
pub fn document(source: &Value) -> Document {
    let source: Map<String, Value> = source.as_object().cloned().unwrap_or_default();
    Document::new(
        source,
        &[("_index", Some("logs".into())), ("_id", Some("1".into()))],
        "2026-01-02T03:04:05Z".into(),
    )
}

/// Runs `processors` on a document with `source`: its source and metadata afterwards (`None` when dropped), or
/// the reason it failed. The stored pipelines are `stored`.
pub fn run_with(
    processors: &Value,
    source: &Value,
    stored: &[(&str, Value)],
) -> Result<Option<Value>, String> {
    let mut parts = run_split(processors, source, stored)?;
    assert!(parts.len() < 2, "{parts:?}");
    Ok(parts.pop())
}

/// As [`run_with`], for a document that may be split: each of the documents it became.
pub fn run_split(
    processors: &Value,
    source: &Value,
    stored: &[(&str, Value)],
) -> Result<Vec<Value>, String> {
    let processors = parse_list(processors, "processors", &Databases::default())
        .map_err(|error| error.reason)?;
    let pipelines: Vec<(String, Arc<Pipeline>)> = stored
        .iter()
        .map(|(id, body)| {
            (
                id.to_string(),
                Arc::new(Pipeline::parse(id, body, &Databases::default()).unwrap()),
            )
        })
        .collect();
    let lookup = |id: &str| {
        pipelines
            .iter()
            .find(|(stored, _)| stored == id)
            .map(|(_, pipeline)| Arc::clone(pipeline))
    };
    let mut env = Env::new(&lookup);
    let mut doc = document(source);
    match run_all(&processors, &[], &mut doc, &mut env) {
        Ok(Flow::Continue) => Ok(vec![Value::Object(doc.into_ctx())]),
        Ok(Flow::Drop) => Ok(Vec::new()),
        Ok(Flow::Split(parts)) => {
            let parts = parts.into_iter().map(Document::into_ctx);
            Ok(parts.map(Value::Object).collect())
        }
        Err(failure) => Err(failure.error.reason),
    }
}

/// Runs one processor `{"<kind>": options}` on `source`: the source afterwards without the metadata, or the reason.
pub fn run(processor: &Value, source: &Value) -> Result<Value, String> {
    let mut ctx = run_with(&json!([processor]), source, &[])?.unwrap_or(Value::Null);
    if let Value::Object(map) = &mut ctx {
        map.remove("_index");
        map.remove("_id");
    }
    Ok(ctx)
}

/// The reason a processor `{"<kind>": options}` is refused.
pub fn refusal(processor: &Value) -> String {
    parse_list(&json!([processor]), "processors", &Databases::default())
        .map_or_else(|error| error.reason, |_| String::new())
}

#[test]
fn ignore_failure_goes_on_and_on_failure_sees_the_failure() {
    let processors = json!([
        {"uppercase": {"field": "n", "ignore_failure": true}},
        {"remove": {"field": "missing", "tag": "t1", "on_failure": [
            {"set": {"field": "why", "value": "{{_ingest.on_failure_message}}|{{_ingest.on_failure_processor_type}}|{{_ingest.on_failure_processor_tag}}"}}
        ]}},
        {"set": {"field": "after", "value": "{{_ingest.on_failure_message}}"}}
    ]);
    let out = run_with(&processors, &json!({"n": 1}), &[])
        .unwrap()
        .unwrap();
    assert_eq!(out["why"], json!("field [missing] doesn't exist|remove|t1"));
    assert_eq!(out["after"], json!(""));
}

#[test]
fn a_failure_in_on_failure_fails_the_document() {
    let processors =
        json!([{"remove": {"field": "q", "on_failure": [{"fail": {"message": "inner"}}]}}]);
    assert_eq!(
        run_with(&processors, &json!({}), &[]),
        Err("inner".to_owned())
    );
}

#[test]
fn drop_stops_the_document() {
    let processors = json!([{"drop": {}}, {"fail": {"message": "never"}}]);
    assert_eq!(run_with(&processors, &json!({}), &[]), Ok(None));
}

#[test]
fn the_trace_shows_each_processor_and_a_pipeline_processor_first() {
    let processors = parse_list(
        &json!([{"set": {"field": "a", "value": 1, "description": "d"}}, {"pipeline": {"name": "inner"}},
                {"fail": {"message": "x", "ignore_failure": true}}]),
        "processors",
        &Databases::default(),
    )
    .unwrap();
    let inner = Arc::new(
        Pipeline::parse(
            "inner",
            &json!({"processors": [{"set": {"field": "b", "value": 2, "tag": "it"}}]}),
            &Databases::default(),
        )
        .unwrap(),
    );
    let lookup = |id: &str| (id == "inner").then(|| Arc::clone(&inner));
    let mut env = Env {
        trace: Some(Vec::new()),
        ..Env::new(&lookup)
    };
    let mut doc = document(&json!({}));
    assert_eq!(
        run_all(&processors, &[], &mut doc, &mut env).ok(),
        Some(Flow::Continue)
    );
    let trace = env.trace.unwrap();
    let kinds: Vec<(&str, Option<&str>, bool)> = trace
        .iter()
        .map(|step| (step.kind.as_str(), step.tag.as_deref(), step.doc.is_some()))
        .collect();
    assert_eq!(
        kinds,
        [
            ("set", None, true),
            ("pipeline", None, false),
            ("set", Some("it"), true),
            ("fail", None, true)
        ]
    );
    assert_eq!(trace[0].description.as_deref(), Some("d"));
    assert_eq!(
        trace[2].doc.as_ref().unwrap().ingest()["pipeline"],
        json!("inner")
    );
    assert!(matches!(trace[3].status, Status::ErrorIgnored(_)));
}

#[test]
fn unknown_unsupported_and_scripted_processors_are_refused() {
    assert_eq!(
        refusal(&json!({"nope": {}})),
        "No processor type exists with name [nope]"
    );
    assert_eq!(
        refusal(&json!({"text_image_embedding": {}})),
        "the [text_image_embedding] processor is not supported by Edgewit"
    );
    assert!(refusal(&json!({"script": {"source": "ctx.a = 1"}})).contains("Painless"));
    assert!(
        refusal(&json!({"set": {"field": "a", "value": 1, "if": "ctx.a == null"}}))
            .contains("Painless")
    );
    assert_eq!(
        refusal(&json!({"set": {"field": "a", "value": 1, "on_failure": []}})),
        "[on_failure] processors list cannot be empty"
    );
    assert_eq!(
        refusal(&json!({"drop": {"x": 1}})),
        "processor [drop] doesn't support one or more provided configuration parameters [x]"
    );
}
