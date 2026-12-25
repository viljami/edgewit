//! From a request to its searches, and from their answers to the scores.

use std::path::Path;

use rstest::rstest;
use serde_json::{Value, json};

use super::{Evaluation, RankEval};
use crate::{error::IndexError, scripts::Scripts};

fn evaluation(body: &str) -> Result<Evaluation, IndexError> {
    RankEval::parse(body)?.evaluation(&Scripts::new(Path::new("/nowhere")))
}

/// An error with those behind it, as `type: reason`.
pub(super) fn shown(error: &IndexError) -> String {
    let behind = error
        .detail
        .as_ref()
        .and_then(|detail| detail.caused_by.as_ref());
    let own = format!("{}: {}", error.kind.as_str(), error.reason);
    behind.map_or(own.clone(), |cause| format!("{own} <- {}", shown(cause)))
}

fn hits(ids: &[&str]) -> Value {
    let hits = ids.iter().map(|id| json!({"_index": "i", "_id": id}));
    json!({"hits": {"hits": hits.collect::<Vec<_>>()}})
}

/// Errors that OpenSearch 3.10.1 gave.
#[rstest]
#[case::no_searches_at_once(
    r#"{"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{"precision":{}},"max_concurrent_searches":0}"#,
    "illegal_argument_exception: maxConcurrentSearchRequests must be positive"
)]
#[case::size_below_zero(
    r#"{"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{"dcg":{"k":-1}}}"#,
    "illegal_argument_exception: [size] parameter cannot be negative, found [-1]"
)]
#[case::no_stored_script(
    r#"{"templates":[{"id":"t","template":{"id":"none"}}],"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{"precision":{}}}"#,
    "resource_not_found_exception: unable to find script [none] in cluster state"
)]
#[case::broken_template(
    r#"{"templates":[{"id":"t","template":{"source":"{{x"}}],"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{"precision":{}}}"#,
    "script_exception: Improperly closed variable @[query-template:1] <- mustache_exception: Improperly closed variable @[query-template:1]"
)]
#[case::other_language(
    r#"{"templates":[{"id":"t","template":{"source":"","lang":"nope"}}],"requests":[{"id":"a","ratings":[],"request":{}}],"metric":{"precision":{}}}"#,
    "illegal_argument_exception: script_lang not supported [nope]"
)]
#[case::template_of_no_json(
    r#"{"templates":[{"id":"t","template":{"source":"{\"size\":{{w}}"}}],"requests":[{"id":"a","ratings":[],"template_id":"t","params":{"w":1}}],"metric":{"precision":{}}}"#,
    "action_request_validation_exception: Validation Failed: 1: no requests added;"
)]
#[case::template_of_no_search(
    r#"{"templates":[{"id":"t","template":{"source":"{\"nope\":1}"}}],"requests":[{"id":"a","ratings":[],"template_id":"t","params":{"w":1}}],"metric":{"precision":{}}}"#,
    "parsing_exception: Unknown key for a VALUE_NUMBER in [nope]."
)]
#[case::template_that_profiles(
    r#"{"templates":[{"id":"t","template":{"source":"{\"profile\":true}"}}],"requests":[{"id":"a","ratings":[],"template_id":"t","params":{"w":1}}],"metric":{"precision":{}}}"#,
    "illegal_argument_exception: Query in rated requests should not use profile."
)]
fn a_request_that_makes_no_searches_is_refused(#[case] body: &str, #[case] error: &str) {
    assert_eq!(shown(&evaluation(body).unwrap_err()), error);
}

/// Where OpenSearch answers with an error of its own code.
#[rstest]
#[case::none(
    "u",
    "{}",
    "[templates] has no template [u], which the request [a] names"
)]
#[case::number(
    "t",
    "{{w}}",
    "The template [t] writes no search for the request [a]: a search is a JSON object"
)]
#[case::nothing(
    "t",
    "",
    "The template [t] writes no search for the request [a]: a search is a JSON object"
)]
fn a_template_without_a_search_is_named(
    #[case] id: &str,
    #[case] source: &str,
    #[case] reason: &str,
) {
    let body = json!({
        "templates": [{"id": "t", "template": {"source": source}}],
        "requests": [{"id": "a", "ratings": [], "template_id": id, "params": {"w": 1}}],
        "metric": {"dcg": {}},
    });
    let error = evaluation(&body.to_string()).unwrap_err();
    assert_eq!(
        shown(&error),
        format!("illegal_argument_exception: {reason}")
    );
}

#[test]
fn searches_find_as_many_documents_as_count_and_show_the_summary_fields() {
    let body = json!({
        "templates": [{"id": "t", "template": {"source": {"query": {"term": {"k": "{{w}}"}}}}}],
        "requests": [
            {"id": "own", "ratings": [], "request": {"size": 1, "_source": ["x"], "from": 2}},
            {"id": "made", "ratings": [], "template_id": "t", "params": {"w": "a"}, "summary_fields": ["n", 5]},
        ],
        "metric": {"precision": {"k": 3}},
    });
    let evaluation = evaluation(&body.to_string()).unwrap();
    assert_eq!(evaluation.max_concurrent_searches, 10);
    let expected = r#"{"a":1}
{"from":2,"size":3,"_source":false}
{"a":1}
{"query":{"term":{"k":"a"}},"size":3,"_source":["n","5"]}
"#;
    assert_eq!(evaluation.searches(&json!({"a": 1})), expected);
}

#[test]
fn the_answer_has_the_mean_the_details_and_the_failures() {
    let request = |id: &str| json!({"id": id, "request": {}, "ratings": [{"_index": "i", "_id": "1", "rating": 2}]});
    let body = json!({
        "templates": [{"id": "t", "template": {"source": "{\"size\":{{w}}"}}],
        "requests": [
            {"id": "broken", "ratings": [], "template_id": "t", "params": {"w": 1}},
            request("all"), request("failed"), request("half"),
        ],
        "metric": {"precision": {}},
    });
    let evaluation = evaluation(&body.to_string()).unwrap();
    let responses = [
        hits(&["1"]),
        json!({"error": "no", "status": 400}),
        hits(&["2", "1"]),
    ];
    let answer = evaluation.answer(
        &responses,
        |error| json!({"error": error.kind.as_str(), "status": 400}),
    );
    let quality = |score: f64, unrated: Value, hits: Value, docs: u32| {
        let details = json!({"precision": {"relevant_docs_retrieved": 1, "docs_retrieved": docs}});
        json!({"metric_score": score, "unrated_docs": unrated, "hits": hits, "metric_details": details})
    };
    let (one, two) = (
        json!({"_index": "i", "_id": "1"}),
        json!({"_index": "i", "_id": "2"}),
    );
    let expected = json!({
        "metric_score": 0.75,
        "details": {
            "all": quality(1.0, json!([]), json!([{"hit": one, "rating": 2}]), 1),
            "half": quality(0.5, json!([two]), json!([{"hit": two, "rating": null}, {"hit": one, "rating": 2}]), 2),
        },
        "failures": {"broken": {"error": "json_parse_exception"}, "failed": {"error": "no"}},
    });
    assert_eq!(answer, expected);
    let none = evaluation.answer(&[], |_| json!({}));
    assert_eq!(none["metric_score"], "NaN");
}

/// OpenSearch sums with compensation: a plain sum of these gives 0.6 and a bit less over 3.
#[test]
fn the_mean_is_compensated() {
    let details =
        json!({"a": {"metric_score": 0.1}, "b": {"metric_score": 0.2}, "c": {"metric_score": 0.3}});
    let mean = super::mean(details.as_object().unwrap());
    assert_eq!(mean, json!(0.6 / 3.0));
}
