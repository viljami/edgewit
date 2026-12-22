//! How long a regular expression may be: `index.max_regex_length`.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/index-settings/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// An index with a `keyword` field `k`, a `text` field `t` and a `long` field `n`.
async fn index() -> String {
    let name = unique_name("limits-regex");
    let body = json!({"mappings": {"properties": {
        "k": {"type": "keyword"}, "t": {"type": "text"}, "n": {"type": "long"},
    }}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    name
}

async fn search(index: &str, query: &Value) -> (StatusCode, Value) {
    let body = json!({"query": query}).to_string();
    call("POST", &format!("/{index}/_search"), Some(&body)).await
}

/// The refusal of a regular expression of `length` characters.
fn too_long(length: usize, used_in: &str, limit: usize) -> String {
    format!(
        "failed to create query: The length of regex [{length}] used in the {used_in} has exceeded the allowed maximum \
         of [{limit}]. This maximum can be set by changing the [index.max_regex_length] index level setting."
    )
}

const REGEXP: &str = "Regexp Query request";
const QUERY_STRING: &str = "[query_string]";

#[rstest]
#[case::regexp(|regex| json!({"regexp": {"k": regex}}), REGEXP)]
#[case::regexp_on_text(|regex| json!({"regexp": {"t": {"value": regex, "case_insensitive": true}}}), REGEXP)]
#[case::regexp_on_an_unmapped_field(|regex| json!({"regexp": {"missing": regex}}), REGEXP)]
#[case::regexp_in_a_bool(|regex| json!({"bool": {"filter": [{"regexp": {"k": regex}}]}}), REGEXP)]
#[case::query_string(|regex| json!({"query_string": {"query": format!("k:/{regex}/")}}), QUERY_STRING)]
#[case::query_string_group(
    |regex| json!({"query_string": {"query": format!("k:(x OR /{regex}/)")}}),
    QUERY_STRING
)]
#[case::lenient_query_string(
    |regex| json!({"query_string": {"query": format!("/{regex}/"), "lenient": true}}),
    QUERY_STRING
)]
#[tokio::test]
async fn a_regular_expression_holds_1000_characters(
    #[case] query: fn(String) -> Value,
    #[case] used_in: &str,
) {
    let name = index().await;

    let (fits, answer) = search(&name, &query("a".repeat(1000))).await;
    let (too_large, error) = search(&name, &query("a".repeat(1001))).await;

    delete_index_quietly(&name).await;
    assert_eq!(fits, StatusCode::OK, "{answer}");
    assert_eq!(too_large, StatusCode::BAD_REQUEST, "{error}");
    let cause = &error["error"]["root_cause"][0];
    assert_eq!(cause["type"], "query_shard_exception");
    assert_eq!(cause["reason"], too_long(1001, used_in, 1000));
}

#[tokio::test]
async fn length_is_counted_as_java_counts_it() {
    let name = index().await;

    let (accented, answer) = search(&name, &json!({"regexp": {"k": "ä".repeat(1000)}})).await;
    let (emoji, error) = search(&name, &json!({"regexp": {"k": "😀".repeat(501)}})).await;

    delete_index_quietly(&name).await;
    assert_eq!(accented, StatusCode::OK, "{answer}");
    assert_eq!(emoji, StatusCode::BAD_REQUEST, "{error}");
    assert_eq!(
        error["error"]["root_cause"][0]["reason"],
        too_long(1002, REGEXP, 1000)
    );
}

#[tokio::test]
async fn the_length_is_checked_before_the_field_and_the_syntax() {
    let name = index().await;

    let (_, long_field) = search(&name, &json!({"regexp": {"n": "a".repeat(1001)}})).await;
    let (_, unclosed) = search(&name, &json!({"regexp": {"k": "(".repeat(1001)}})).await;

    delete_index_quietly(&name).await;
    for error in [long_field, unclosed] {
        assert_eq!(
            error["error"]["root_cause"][0]["reason"],
            too_long(1001, REGEXP, 1000),
            "{error}"
        );
    }
}

#[tokio::test]
async fn count_and_explain_refuse_what_a_search_refuses() {
    let name = index().await;
    let document = format!("/{name}/_doc/1?refresh=true");
    let (written, _) = call("PUT", &document, Some(r#"{"k":"a"}"#)).await;
    assert_eq!(written, StatusCode::CREATED);
    let body = json!({"query": {"regexp": {"k": "a".repeat(1001)}}}).to_string();

    let (count_status, count) = call("POST", &format!("/{name}/_count"), Some(&body)).await;
    let explain = refused("POST", &format!("/{name}/_explain/1"), Some(&body)).await;

    delete_index_quietly(&name).await;
    assert_eq!(count_status, StatusCode::BAD_REQUEST, "{count}");
    assert_eq!(
        count["error"]["root_cause"][0]["reason"],
        too_long(1001, REGEXP, 1000)
    );
    assert_eq!(
        explain,
        (
            400,
            "query_shard_exception".to_owned(),
            too_long(1001, REGEXP, 1000)
        )
    );
}

#[tokio::test]
async fn the_index_setting_changes_the_limit() {
    let name = index().await;
    let settings = format!("/{name}/_settings");
    let regexp = |length: usize| json!({"regexp": {"k": "a".repeat(length)}});

    ok(
        "PUT",
        &settings,
        Some(r#"{"index.max_regex_length": 2000}"#),
    )
    .await;
    let (raised, answer) = search(&name, &regexp(2000)).await;
    let (_, error) = search(&name, &regexp(2001)).await;
    let shown = ok("GET", &settings, None).await;
    ok(
        "PUT",
        &settings,
        Some(r#"{"index.max_regex_length": null}"#),
    )
    .await;
    let (reset, _) = search(&name, &regexp(1001)).await;
    let mut wrong = Vec::new();
    for value in ["0", "-1", "\"x\"", "3000000000"] {
        let body = format!(r#"{{"index.max_regex_length": {value}}}"#);
        wrong.push(refused("PUT", &settings, Some(&body)).await);
    }

    delete_index_quietly(&name).await;
    assert_eq!(raised, StatusCode::OK, "{answer}");
    assert_eq!(
        error["error"]["root_cause"][0]["reason"],
        too_long(2001, REGEXP, 2000)
    );
    assert_eq!(
        shown[&name]["settings"]["index"]["max_regex_length"],
        "2000"
    );
    assert_eq!(reset, StatusCode::BAD_REQUEST);
    let reasons: Vec<&str> = wrong
        .iter()
        .map(|(status, kind, reason)| {
            assert_eq!(
                (*status, kind.as_str()),
                (400, "illegal_argument_exception")
            );
            reason.as_str()
        })
        .collect();
    assert_eq!(
        reasons,
        [
            "Failed to parse value [0] for setting [index.max_regex_length] must be >= 1",
            "Failed to parse value [-1] for setting [index.max_regex_length] must be >= 1",
            "Failed to parse value [x] for setting [index.max_regex_length]",
            "Failed to parse value [3000000000] for setting [index.max_regex_length]",
        ]
    );
}
