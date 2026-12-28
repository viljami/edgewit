//! Where an `indexed_shape` is in a request, and how the shape is put there.

use rstest::rstest;
use serde_json::{Value, json};

use super::indexed::{fill, may_be_in, places};
use crate::{error::IndexError, json_tree, search::query};

/// What a `percolate` with the parameters `more` is given of the document that `answer` shows.
fn percolated(more: &Value, answer: &Value) -> Value {
    let mut query = json!({"field": "q", "index": "i", "id": "x"});
    for (name, value) in more.as_object().unwrap() {
        query[name] = value.clone();
    }
    let request =
        json!({"query": {"nested": {"path": "o", "query": {"percolate": query}}}}).to_string();
    assert!(may_be_in(request.as_bytes()));
    let place = places(&request).remove(0);
    let found = place.found_in(answer);
    let filled: Value = serde_json::from_str(&fill(&request, &[(place, found)])).unwrap();
    filled["query"]["nested"]["query"]["percolate"].clone()
}

#[rstest]
#[case::any_version(json!({}))]
#[case::this_version(json!({"version": 2}))]
#[case::written_as_text(json!({"version": "2"}))]
fn a_percolate_is_given_the_whole_document(#[case] more: Value) {
    let answer = json!({"found": true, "_version": 2, "_source": {"shape": 1}});
    assert_eq!(
        percolated(&more, &answer)["_edgewit_shape"],
        json!({"shape": 1})
    );
}

#[rstest]
#[case::missing(json!({"found": false}), "resource_not_found_exception", "indexed document [i/x] couldn't be found")]
#[case::without_source(json!({"found": true, "_version": 1}), "illegal_argument_exception", "indexed document [i/x] source disabled")]
#[case::other_version(
    json!({"found": true, "_version": 2, "_source": {}}),
    "version_conflict_engine_exception",
    "[x]: version conflict, current version [2] is different than the one provided [1]"
)]
fn a_percolate_is_given_why_there_is_no_document(
    #[case] answer: Value,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let filled = percolated(&json!({"version": 1}), &answer);
    assert_eq!(filled["_edgewit_refused"], json!([kind, reason]));
    let request = json!({ "percolate": filled }).to_string();
    let error = query::parse(&json_tree::parse(&request).unwrap()).unwrap_err();
    assert_eq!((error.kind.as_str(), &*error.reason), (kind, reason));
}

#[rstest]
#[case::given(json!({"percolate": {"field": "q", "document": {"id": "1", "index": "i"}}}))]
#[case::without_an_index(json!({"percolate": {"field": "q", "id": "1"}}))]
fn a_percolate_that_names_no_document_has_no_place(#[case] query: Value) {
    assert!(places(&json!({ "query": query }).to_string()).is_empty());
}

#[test]
fn each_place_is_found_and_filled() {
    let request = "{\"query\": {\"bool\": {\"filter\": [\n  {\"geo_shape\": {\"é\": {\"indexed_shape\": {\"id\": 1}}}},\n\
                   {\"geo_shape\": {\"s\": {\"indexed_shape\":\n {\"id\": \"x\", \"index\": \"i\", \"routing\": \"r\"}}}}]}}}";
    let found = places(request);
    let shown: Vec<_> = found
        .iter()
        .map(|place| {
            (
                place.index.as_str(),
                place.id.as_str(),
                place.routing.as_deref(),
            )
        })
        .collect();
    assert_eq!(shown, [("shapes", "1", None), ("i", "x", Some("r"))]);
    let answers = [
        found[0].found_in(&json!({"_source": {"shape": "POINT (1 2)"}})),
        found[1].found_in(&json!({"found": false})),
    ];
    let off = found[1].found_in(&json!({"found": true})).unwrap_err();
    assert_eq!(off.reason, "Shape with ID [x] source disabled");
    let filled = fill(request, &found.into_iter().zip(answers).collect::<Vec<_>>());
    let filled: Value = serde_json::from_str(&filled).unwrap();
    let filters = &filled["query"]["bool"]["filter"];
    assert_eq!(
        filters[0]["geo_shape"]["é"]["indexed_shape"],
        json!({"id": 1, "_edgewit_shape": "POINT (1 2)"})
    );
    assert_eq!(
        filters[1]["geo_shape"]["s"]["indexed_shape"]["_edgewit_refused"],
        json!(["illegal_argument_exception", "Shape with ID [x] not found"])
    );
}

#[rstest]
#[case::no_json("{\"indexed_shape\": {\"id\": \"1\"}")]
#[case::beside_a_shape("{\"s\": {\"shape\": \"POINT (1 2)\", \"indexed_shape\": {\"id\": \"1\"}}}")]
#[case::without_an_id("{\"indexed_shape\": {\"index\": \"i\"}}")]
#[case::no_object("{\"indexed_shape\": \"1\"}")]
fn nothing_is_read_for_other_requests(#[case] request: &str) {
    assert_eq!(places(request), []);
}

#[test]
fn a_shape_that_is_null_leaves_the_place_to_ask() {
    let found = places("{\"s\": {\"shape\": null, \"indexed_shape\": {\"id\": \"1\"}}}");
    assert_eq!(found.len(), 1);
}

#[rstest]
#[case("{\"indexed_shape\": 1}", true)]
#[case("indexed_shape", true)]
#[case("{\"indexed\": 1}", false)]
#[case("", false)]
fn a_body_without_the_name_is_not_parsed(#[case] body: &str, #[case] expected: bool) {
    assert_eq!(may_be_in(body.as_bytes()), expected);
}

fn refusal(body: &Value) -> IndexError {
    query::parse(&json_tree::parse(&body.to_string()).unwrap()).unwrap_err()
}

#[test]
fn a_place_that_the_server_did_not_read_is_refused() {
    let error = refusal(&json!({"geo_shape": {"s": {"indexed_shape": {"id": "1"}}}}));
    assert_eq!(
        error.reason,
        "[geo_shape] with an [indexed_shape] is not supported here by Edgewit"
    );
}

#[rstest]
#[case("illegal_state_exception")]
#[case("index_not_found_exception")]
#[case("security_exception")]
#[case("illegal_argument_exception")]
fn the_reason_that_the_server_was_given_is_the_error(#[case] kind: &str) {
    let place = json!({"id": "1", "_edgewit_refused": [kind, "why"]});
    let error = refusal(&json!({"geo_shape": {"s": {"indexed_shape": place}}}));
    assert_eq!((error.kind.as_str(), error.reason.as_str()), (kind, "why"));
}

#[rstest]
#[case::missing(IndexError::not_found("i").for_documents())]
#[case::missing_in_a_search(IndexError::not_found("i"))]
#[case::closed(IndexError::closed("i", "u"))]
#[case::without_an_index(IndexError::security("no"))]
fn the_error_of_the_read_comes_back_with_its_index(#[case] error: IndexError) {
    let query = json!({"geo_shape": {"s": {"indexed_shape": {"id": "1"}}}}).to_string();
    let place = places(&query).remove(0);

    let filled = fill(&query, &[(place, Err(error.clone()))]);

    let given = refusal(&serde_json::from_str(&filled).unwrap());
    let named = |error: IndexError| {
        let IndexError {
            kind,
            reason,
            index,
            index_uuid,
            resource_type,
            ..
        } = error;
        (kind, reason, index, index_uuid, resource_type)
    };
    assert_eq!(named(given), named(error));
}

#[test]
fn the_term_strategy_has_one_relation() {
    let of = |relation: &str| json!({"geo_shape": {"s": {"shape": "POINT (1 2)", "strategy": "term", "relation": relation}}});
    let node = json_tree::parse(&of("intersects").to_string()).unwrap();
    assert!(query::parse(&node).is_ok());
    assert_eq!(
        refusal(&of("within")).reason,
        "strategy [term] only supports relation [intersects] found relation [within]"
    );
}
