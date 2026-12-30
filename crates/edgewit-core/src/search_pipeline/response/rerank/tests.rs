//! The options, the texts and numbers of the hits, and their new order. What OpenSearch answers to the same was measured
//! when this was written.

use rstest::rstest;
use serde_json::json;

use super::*;
use crate::{
    ingest::models::{Models, Request, Wish},
    search_pipeline::{State, Watch},
};

fn parsed(options: &Value) -> Result<Rerank, IndexError> {
    let options = options.as_object().unwrap().clone();
    parse(&mut Config::new("rerank", None, options))
}

fn by_model(fields: &Value) -> Value {
    json!({"ml_opensearch": {"model_id": "m"}, "context": {"document_fields": fields}})
}

/// `answer` after the processor with these `options`, for a search with the text `q`.
fn after(options: &Value, answer: &mut Value, models: &mut Models) -> Result<(), String> {
    let search = json!({"ext": {"rerank": {"query_context": {"query_text": "q"}}}});
    let mut context = Context {
        state: &State::default(),
        search: search.as_object().unwrap(),
        models,
        used: &mut Vec::new(),
        watch: &mut Watch::default(),
    };
    let ran = parsed(options).unwrap().run(answer, &mut context);
    ran.map_err(|error| error.reason)
}

/// The hits after a rerank by the field `n`, with these further options.
fn by_field(more: &Value, sources: &[Value]) -> Result<Value, String> {
    let mut options = json!({"target_field": "n"});
    let more = more.as_object().unwrap().clone();
    options.as_object_mut().unwrap().extend(more);
    let hits = sources
        .iter()
        .enumerate()
        .map(|(id, source)| json!({"_id": id.to_string(), "_score": 0.25, "_source": source}));
    let mut answer = json!({"hits": {"hits": hits.collect::<Value>()}});
    after(
        &json!({"by_field": options}),
        &mut answer,
        &mut Models::default(),
    )?;
    Ok(answer["hits"].take())
}

#[test]
fn hits_are_sorted_by_a_number_that_they_have() {
    let sources = [
        json!({"n": 1}),
        json!({"n": "2.5"}),
        json!({"n": -3}),
        json!({"n": 2.5}),
    ];
    let hits = by_field(&json!({}), &sources).unwrap();
    let expected = json!({"max_score": 2.5, "hits": [
        {"_id": "1", "_score": 2.5, "_source": {"n": "2.5"}},
        {"_id": "3", "_score": 2.5, "_source": {"n": 2.5}},
        {"_id": "0", "_score": 1.0, "_source": {"n": 1}},
        {"_id": "2", "_score": -3.0, "_source": {"n": -3}},
    ]});
    assert_eq!(hits, expected);
}

#[rstest]
#[case::removed(json!({"remove_target_field": true}), json!({"a": 1}))]
#[case::kept(json!({"keep_previous_score": true}), json!({"a": 1, "n": 7, "previous_score": 0.25}))]
#[case::named(
    json!({"keep_previous_score": true, "previous_score_field": "a"}),
    json!({"a": 0.25, "n": 7})
)]
#[case::not_kept(json!({"previous_score_field": "a"}), json!({"a": 1, "n": 7}))]
fn the_source_says_what_the_options_ask(#[case] options: Value, #[case] expected: Value) {
    let hits = by_field(&options, &[json!({"a": 1, "n": 7})]).unwrap();
    assert_eq!(hits["hits"][0]["_source"], expected);
}

#[rstest]
#[case::missing(json!({}), "The field to rerank by is not found at hit [1]")]
#[case::no_source(json!(null), "There is no source field to be able to perform rerank on hit [1]")]
#[case::text(
    json!({"n": "x"}),
    "The field mapping to rerank by [x] is not Numerical, instead of type [String]"
)]
#[case::boolean(
    json!({"n": true}),
    "The field mapping to rerank by [true] is not Numerical, instead of type [Boolean]"
)]
#[case::list(
    json!({"n": [1, 2]}),
    "The field mapping to rerank by [[1, 2]] is not Numerical, instead of type [ArrayList]"
)]
fn a_hit_without_a_number_is_refused(#[case] source: Value, #[case] reason: &str) {
    let refused = by_field(&json!({}), &[json!({"n": 1}), source]).unwrap_err();
    assert_eq!(refused, reason);
}

#[test]
fn a_model_reads_the_fields_of_each_hit_and_gives_the_scores() {
    let mut answer = json!({"hits": {"total": 3, "hits": [
        {"_id": "1", "_source": {"t": "one", "n": 5, "l": ["x", "y"]}},
        {"_id": "2", "_source": {"t": "two", "l": [1, 2]}, "fields": {"t": ["shown", "not"]}},
        {"_id": "3", "_source": {}, "fields": {"t": []}},
    ]}});
    let options = by_model(&json!(["t", "n", "l"]));
    let mut models = Models::default();
    let before = answer.clone();
    after(&options, &mut answer, &mut models).unwrap();
    assert_eq!(answer, before, "nothing happens before the model answered");
    let requests = models.requests();
    let expected = Request {
        model: "m".to_owned(),
        wish: Wish::Score("q".to_owned()),
        texts: ["one5[x, y]", "shown1 2", "null"]
            .map(str::to_owned)
            .to_vec(),
    };
    assert_eq!(requests, std::slice::from_ref(&expected));
    models.answer(expected, Ok(vec![json!(-1), json!(0.5), json!("2")]));
    after(&options, &mut answer, &mut models).unwrap();
    assert_eq!(answer["profile"], json!({"shards": []}));
    assert_eq!(answer["hits"]["max_score"], json!(2.0));
    let order: Vec<(&Value, &Value)> = hits(&mut answer)
        .iter()
        .map(|hit| (&hit["_id"], &hit["_score"]))
        .collect();
    assert_eq!(json!(order), json!([["3", 2.0], ["2", 0.5], ["1", -1.0]]));
}

#[test]
fn a_model_that_gives_no_number_is_refused() {
    let mut answer = json!({"hits": {"hits": [{"_id": "1", "_source": {"t": "one"}}]}});
    let options = by_model(&json!(["t"]));
    let mut models = Models::default();
    after(&options, &mut answer, &mut models).unwrap();
    let [request] = models.requests().try_into().unwrap();
    models.answer(request, Ok(vec![json!([1, 2])]));
    let refused = after(&options, &mut answer, &mut models).unwrap_err();
    assert_eq!(refused, "the model [m] gave [[1,2]] as a score");
}

#[test]
fn an_answer_without_hits_stays_and_asks_nothing() {
    let mut answer = json!({"hits": {"total": 0, "hits": []}});
    let before = answer.clone();
    let mut models = Models::default();
    after(&by_model(&json!(["t"])), &mut answer, &mut models).unwrap();
    assert_eq!((answer, models.pending()), (before, 0));
}

#[test]
fn a_pipeline_that_names_no_fields_is_refused_when_it_runs() {
    let options = json!({"ml_opensearch": {"model_id": "m"}, "context": {}});
    let mut answer = json!({"hits": {"hits": [{"_id": "1", "_source": {}}]}});
    let refused = after(&options, &mut answer, &mut Models::default()).unwrap_err();
    assert!(
        refused.starts_with("No document context found!"),
        "{refused}"
    );
}

#[test]
fn the_most_fields_are_fine() {
    assert!(parsed(&by_model(&json!(vec!["t"; 50]))).is_ok());
}

#[rstest]
#[case::no_kind(json!({}), "No rerank type found. Possible rerank types are: [ml_opensearch, by_field]")]
#[case::two_kinds(
    json!({"by_field": {}, "ml_opensearch": {}}),
    "Multiple rerank types found: [by_field, ml_opensearch]. Only one is permitted."
)]
#[case::no_map(
    json!({"by_field": 5}),
    "[by_field] property isn't a map, but of type [java.lang.Integer]"
)]
#[case::no_context(json!({"ml_opensearch": {"model_id": "m"}}), "[context] required property is missing")]
#[case::no_model(
    json!({"ml_opensearch": {}, "context": {}}),
    "[model_id] required property is missing"
)]
#[case::no_target(json!({"by_field": {}}), "[target_field] required property is missing")]
#[case::another_context(
    json!({"ml_opensearch": {"model_id": "m"}, "context": {"zork": 1}}),
    "unrecognized context field: zork"
)]
#[case::no_list(by_model(&json!("t")), "document_fields must be a list of field names")]
#[case::no_names(by_model(&json!([1])), "document_fields must be a list of field names")]
#[case::no_fields(by_model(&json!([])), "document_fields must be nonempty")]
#[case::many_fields(
    by_model(&json!(vec!["t"; 51])),
    "document_fields must not contain more than 50 fields. Configure by setting \
     plugins.neural_search.reranker_max_document_fields"
)]
fn options_that_make_no_rerank_are_refused(#[case] options: Value, #[case] reason: &str) {
    assert_eq!(parsed(&options).unwrap_err().reason, reason);
}
