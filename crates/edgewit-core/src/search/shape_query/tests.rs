//! Where an `indexed_shape` is in a request, and how the shape is put there.

use rstest::rstest;
use serde_json::{Value, json};

use super::indexed::{fill, may_be_in, places};
use crate::{error::IndexError, json_tree, search::query};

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
        found[0].shape_in(Some(&json!({"shape": "POINT (1 2)"}))),
        found[1].shape_in(None),
    ];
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
