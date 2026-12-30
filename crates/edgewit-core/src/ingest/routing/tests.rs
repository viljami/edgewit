//! What the routing processors, and `split_to_fields`, make of documents and searches: each as OpenSearch 3.10.1 answered
//! it. The compat tests (`routing_processors.rs`) ask OpenSearch the same list again.

use std::collections::BTreeSet;

use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    error::IndexError,
    ingest::{Pipeline, Stores, document::Document, processor::Env},
    routing::Placement,
    search_pipeline::{self, State, Watch},
};

const LIST: &str = include_str!("routings.json");

/// How many shards the index of the searches has, and how many documents, whose ids are their numbers.
const SHARDS: u32 = 7;
const DOCUMENTS: usize = 60;

fn list(name: &str) -> Vec<Value> {
    let mut list: Value = serde_json::from_str(LIST).unwrap();
    let Value::Array(cases) = list[name].take() else {
        panic!("no {name}")
    };
    cases
}

fn shown(error: &IndexError) -> Value {
    json!([error.kind.as_str(), error.reason])
}

fn expected(answer: &Value) -> Option<Value> {
    let error = answer.get("error")?;
    Some(json!([error["type"], error["reason"]]))
}

/// The source and the `_routing` of `doc` after `processor`.
fn ingested(processor: &Value, doc: &Value) -> Result<Value, IndexError> {
    let body = json!({"processors": [processor]});
    let pipeline = Pipeline::parse("p", &body, &Stores::default())?;
    let text = |name| doc[name].as_str().map(str::to_owned);
    let metadata = ["_index", "_id", "_routing"].map(|name| (name, text(name)));
    let source = doc["_source"].as_object().unwrap().clone();
    let mut doc = Document::new(source, &metadata, "2026-01-02T03:04:05Z".into());
    let none = |_: &str| None;
    let ran = pipeline.run("p", &mut doc, &mut Env::new(&none));
    ran?;
    let mut source = doc.into_ctx();
    let routing = source.remove("_routing").unwrap_or_default();
    source.retain(|name, _| !name.starts_with('_'));
    Ok(json!({"routing": routing, "source": source}))
}

#[test]
fn documents_get_the_routing_that_opensearch_gives_them() {
    for case in list("ingest") {
        let answer = &case["answer"];
        match ingested(&case["processor"], &case["doc"]) {
            Ok(got) => assert_eq!(&got, answer, "{case}"),
            Err(error) => assert_eq!(Some(shown(&error)), expected(answer), "{case}"),
        }
    }
}

/// The `routing` that a search for `query` has after `processors`, which came with `routing`.
fn searched(
    processors: &Value,
    query: &Value,
    routing: Option<&str>,
) -> Result<Option<String>, IndexError> {
    let body = json!({"request_processors": processors});
    let pipeline = search_pipeline::Pipeline::parse("p", &body, None)?;
    let mut search = Map::new();
    if !query.is_null() {
        search.insert("query".to_owned(), query.clone());
    }
    let mut state = State::routed(routing.map(str::to_owned), Watch::default());
    pipeline.before(&mut search, &mut state, 0)?;
    Ok(state.routing)
}

#[test]
fn searches_reach_the_shards_that_they_reach_in_opensearch() {
    let placement = Placement::new(SHARDS);
    for case in list("searches") {
        let answer = &case["answer"];
        let given = case["routing"].as_str();
        let routing = match searched(&case["processors"], &case["query"], given) {
            Ok(routing) => routing.filter(|routing| !routing.is_empty()),
            Err(error) => {
                assert_eq!(Some(shown(&error)), expected(answer), "{case}");
                continue;
            }
        };
        let reached = routing.map_or_else(
            || (0..SHARDS).collect(),
            |routing| placement.reached(&routing),
        );
        assert_eq!(json!(reached.len()), answer["shards"], "{case}");
        let ids: BTreeSet<String> = (0..DOCUMENTS)
            .map(|id| id.to_string())
            .filter(|id| reached.contains(&placement.shard(id, None)))
            .collect();
        let ids = Vec::from_iter(ids).join(" ");
        assert_eq!(json!(ids), answer["ids"], "{case}");
    }
}

/// OpenSearch puts the separator into a Java replacement, which gives `$` and `\` a meaning and fails on them.
#[rstest]
#[case::dollar("$", "a$b")]
#[case::backslash("\\", "a\\b")]
fn a_repeated_separator_counts_once_whatever_it_is(#[case] separator: &str, #[case] once: &str) {
    let routing = |path: String| {
        let processor =
            json!({"hierarchical_routing": {"path_field": "p", "path_separator": separator}});
        ingested(&processor, &json!({"_source": {"p": path}})).unwrap()["routing"].take()
    };
    let twice = once.replace(separator, &separator.repeat(2));
    assert_eq!(routing(once.to_owned()), routing(twice));
}

/// A search of more than 100 days reaches the shards of the first 100.
#[test]
fn a_long_range_ends_after_a_hundred_buckets() {
    let processors =
        json!([{"temporal_routing_search": {"timestamp_field": "d", "granularity": "day"}}]);
    let query = json!({"range": {"d": {"gte": "2024-01-01", "lte": "2025-01-01"}}});
    let routing = searched(&processors, &query, None).unwrap().unwrap();
    assert_eq!(routing.split(',').count(), 100);
    assert!(routing.ends_with(",2024-04-09"), "{routing}");
}

#[rstest]
#[case::weeks("week", "2024-01-02", "2024-01-16", "2024-W01,2024-W02,2024-W03")]
#[case::months("month", "2023-12-31", "2024-02-01", "2023-12,2024-01,2024-02")]
#[case::another_time_zone(
    "day",
    "2024-01-01T23:00:00-05:00",
    "2024-01-02T03:00:00Z",
    "2024-01-01"
)]
fn a_range_has_each_stretch_once(
    #[case] granularity: &str,
    #[case] from: &str,
    #[case] to: &str,
    #[case] expected: &str,
) {
    let options = json!({"timestamp_field": "d", "granularity": granularity});
    let processors = json!([{ "temporal_routing_search": options }]);
    let query = json!({"range": {"d": {"gte": from, "lte": to}}});
    let hybrid = json!({"hybrid": {"queries": [query]}});
    for query in [query, hybrid] {
        let routing = searched(&processors, &query, None).unwrap();
        assert_eq!(routing.as_deref(), Some(expected), "{query}");
    }
}
