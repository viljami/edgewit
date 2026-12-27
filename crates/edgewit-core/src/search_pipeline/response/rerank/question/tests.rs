//! The text that hits are compared with, and what is said of a search without one.

use rstest::rstest;
use serde_json::json;

use super::*;

/// The text for a search with this `query_context`.
fn text(context: &Value) -> Result<String, String> {
    let search = json!({
        "query": {"bool": {
            "must": {"match": {"title": "a cat"}},
            "should": [{"term": {"kind": "pet"}}, {"wildcard": {"name": {"value": "c*"}}}],
            "filter": [{"match": {"title": {"query": "long"}}}, {"prefix": {"n": 5}}],
        }},
        "sort": ["title"],
        "match": {"title": "no query"},
        "ext": {"rerank": {"query_context": context}},
    });
    read(search.as_object().unwrap()).map_err(|error| error.reason)
}

#[rstest]
#[case::given(json!({"query_text": "a question"}), "a question")]
#[case::empty(json!({"query_text": ""}), "")]
#[case::a_clause_that_is_no_list(at("query.bool.must.0.match.title.query"), "a cat")]
#[case::term(at("query.bool.should.0.term.kind.value"), "pet")]
#[case::wildcard(at("query.bool.should.1.wildcard.name.wildcard"), "c*")]
#[case::written_out_already(at("query.bool.filter.0.match.title.query"), "long")]
#[case::in_a_list(at("sort.0"), "title")]
#[case::only_the_query_is_written_out(at("match.title"), "no query")]
fn the_text_is_given_or_somewhere_in_the_search(#[case] context: Value, #[case] expected: &str) {
    assert_eq!(text(&context).as_deref(), Ok(expected));
}

fn at(path: &str) -> Value {
    json!({"query_text_path": path})
}

const NO_TEXT: &str = "query_text_path must point to a string field";

#[rstest]
#[case::both(
    json!({"query_text": "a", "query_text_path": "b"}),
    "Cannot specify both \"query_text\" and \"query_text_path\""
)]
#[case::neither(json!({}), "Must specify either \"query_text\" or \"query_text_path\"")]
#[case::no_map(json!("a"), "query_context must be a map")]
#[case::no_text(json!({"query_text": 5}), "query_text must be a string")]
#[case::path_to_a_map(at("query.bool"), NO_TEXT)]
#[case::path_to_a_number(at("query.bool.filter.1.prefix.n.value"), NO_TEXT)]
#[case::path_to_nothing(at("query.match"), NO_TEXT)]
#[case::path_after_a_list(at("sort.7"), NO_TEXT)]
#[case::path_of_one_step(at("query"), NO_TEXT)]
#[case::no_path(json!({"query_text_path": 5}), NO_TEXT)]
fn a_search_without_a_text_is_refused(#[case] context: Value, #[case] reason: &str) {
    assert_eq!(text(&context), Err(reason.to_owned()));
}

#[test]
fn a_search_without_a_context_is_refused() {
    let refused = read(&Map::new()).unwrap_err();
    assert_eq!(refused.reason, "must specify query_context");
}

#[rstest]
#[case::the_most_characters("x".repeat(1000), NO_TEXT)]
#[case::characters("x".repeat(1001), "query_text_path exceeded the maximum path length of 1000 characters")]
#[case::the_most_steps(["x"; 20].join("."), NO_TEXT)]
#[case::steps(["x"; 21].join("."), "query_text_path exceeded the maximum path length of 20 nested fields")]
fn a_path_has_an_end(#[case] path: String, #[case] reason: &str) {
    assert_eq!(text(&at(&path)), Err(reason.to_owned()));
}
