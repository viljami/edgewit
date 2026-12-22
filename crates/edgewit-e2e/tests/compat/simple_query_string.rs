//! The operators of `simple_query_string`, how they join, and its `flags`, as OpenSearch 3.10.1 reads them.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/simple-query-string/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
};

const DOCUMENTS: [&str; 5] = [
    "new york",
    "new jersey",
    "yorker",
    "york new",
    "New-York 3 city",
];

/// The answer to a `simple_query_string` for `text` with `options`, over [`DOCUMENTS`] with ids `1` to `5`.
async fn search(text: &str, options: &Value) -> (StatusCode, Value) {
    let index = unique_name("sqs");
    let body = json!({"mappings": {"properties": {"t": {"type": "text"}}}});
    let created = put_index(&index, Some(&body)).await;
    assert_eq!(created.status(), StatusCode::OK);
    for (n, document) in DOCUMENTS.iter().enumerate() {
        let path = format!("/{index}/_doc/{}?refresh=true", n + 1);
        let source = json!({"t": document}).to_string();
        let (status, answer) = call("PUT", &path, Some(&source)).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    let mut query = json!({"query": text, "fields": ["t"]});
    for (name, value) in options.as_object().into_iter().flatten() {
        query[name] = value.clone();
    }
    let body = json!({"query": {"simple_query_string": query}}).to_string();
    let answer = call("POST", &format!("/{index}/_search"), Some(&body)).await;
    delete_index_quietly(&index).await;
    answer
}

/// The ids of the hits, sorted.
fn ids(answer: &Value) -> Vec<&str> {
    let hits = answer["hits"]["hits"].as_array();
    let hits = hits.unwrap_or_else(|| panic!("{answer}"));
    let mut ids: Vec<&str> = hits
        .iter()
        .map(|hit| hit["_id"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    ids
}

#[rstest]
#[case::negated_word_is_one_of_the_words("new -york", &["1", "2", "3", "4", "5"])]
#[case::negated_word_required("new + -york", &["2"])]
#[case::negated_twice("--york", &["1", "4", "5"])]
#[case::nothing("", &[])]
#[case::operator_alone("+", &[])]
#[case::operators_join_what_stands_before("new | york + jersey", &["2"])]
#[case::group("(new + york) | yorker", &["1", "3", "4", "5"])]
#[case::empty_group("() + jersey", &["2"])]
#[case::unclosed_group("(york + new", &["1", "4", "5"])]
#[case::phrase("\"york new\"", &["4"])]
#[case::phrase_with_slop("\"new city\"~2", &["5"])]
#[case::unclosed_phrase("\"york new", &["1", "2", "4", "5"])]
#[case::prefix("yor*", &["1", "3", "4", "5"])]
#[case::escaped_star("yor\\*", &[])]
#[case::fuzzy("yorc~1", &["1", "4", "5"])]
#[case::fuzzy_without_a_number("yorc~", &["1", "4", "5"])]
#[case::fuzzy_by_no_edits("yorc~0", &[])]
#[case::fuzzy_by_no_number("yorc~x", &[])]
#[tokio::test]
async fn simple_query_strings_join_their_words(#[case] text: &str, #[case] expected: &[&str]) {
    let (_, answer) = search(text, &Value::Null).await;
    assert_eq!(ids(&answer), expected);
}

#[rstest]
#[case::prefix_off("yor*", json!("NONE"), &[])]
#[case::prefix_on("yor*", json!("PHRASE|PREFIX"), &["1", "3", "4", "5"])]
#[case::in_any_case("yor*", json!("prefix"), &["1", "3", "4", "5"])]
#[case::as_a_number("yor*", json!(8), &["1", "3", "4", "5"])]
#[case::and_off("new + york", json!("PREFIX"), &["1", "2", "4", "5"])]
#[case::fuzzy_off("yorc~1", json!("PREFIX"), &[])]
#[case::not_off("new -york", json!("OR"), &["1", "2", "4", "5"])]
#[tokio::test]
async fn flags_choose_the_operators_of_a_simple_query_string(
    #[case] text: &str,
    #[case] flags: Value,
    #[case] expected: &[&str],
) {
    let (_, answer) = search(text, &json!({"flags": flags})).await;
    assert_eq!(ids(&answer), expected);
}

#[tokio::test]
async fn fuzzy_words_of_a_simple_query_string_keep_their_first_letters() {
    let (_, answer) = search("yorc~1", &json!({"fuzzy_prefix_length": 4})).await;
    assert_eq!(ids(&answer), [""; 0]);
}

#[rstest]
#[case::flag(
    json!({"flags": "PREFIX|bogus"}),
    "illegal_argument_exception",
    "Unknown simple_query_string flag [bogus]"
)]
#[case::parameter(
    json!({"type": "phrase"}),
    "parsing_exception",
    "[simple_query_string] unsupported field [type]"
)]
#[tokio::test]
async fn a_simple_query_string_refuses_what_it_does_not_have(
    #[case] options: Value,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let (status, answer) = search("new", &options).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let cause = &answer["error"]["root_cause"][0];
    assert_eq!(cause["type"], kind, "{answer}");
    assert_eq!(cause["reason"], reason);
}
