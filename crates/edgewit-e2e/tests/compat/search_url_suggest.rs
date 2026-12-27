//! `suggest_field`, `phase_took` and `cancel_after_time_interval` in the URL of a search (ADR 0358).
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

const MATCHES: &str =
    r#"{"query": {"match_all": {}}, "suggest": {"x": {"text": "fax", "term": {"field": "t"}}}}"#;

/// The status and the answer to a search with `url` and `body` of an index with one document.
async fn search(url: &str, body: Option<&str>) -> (u16, Value) {
    let index = unique_name("suggested");
    let settings = json!({"settings": {"number_of_shards": 1}});
    assert!(
        put_index(&index, Some(&settings))
            .await
            .status()
            .is_success()
    );
    let path = format!("/{index}/_doc/1?refresh=true");
    call("PUT", &path, Some(r#"{"t": "brown fox"}"#)).await;
    let (status, answer) = call("POST", &format!("/{index}/_search?{url}"), body).await;
    delete_index_quietly(&index).await;
    let text = answer.to_string().replace(&index, "{index}");
    (status.as_u16(), serde_json::from_str(&text).unwrap())
}

#[rstest]
#[case::words("suggest_text=broun", json!([{"text": "broun", "offset": 0, "length": 5, "options": [{"text": "brown", "score": 0.8, "freq": 1}]}]))]
#[case::of_the_query("q=broun", json!([{"text": "broun", "offset": 0, "length": 5, "options": [{"text": "brown", "score": 0.8, "freq": 1}]}]))]
#[case::no_words("suggest_text=", json!([]))]
#[tokio::test]
async fn a_field_in_the_url_has_suggestions(#[case] url: &str, #[case] expected: Value) {
    let url = format!("suggest_field=t&suggest_mode=ALWAYS&{url}");
    let (status, answer) = search(&url, None).await;
    assert_eq!(status, 200, "{answer}");
    assert_eq!(answer["suggest"], json!({"t": expected}));
    assert_eq!(answer["hits"]["total"]["value"], 0);
}

#[tokio::test]
async fn the_url_replaces_the_suggesters_of_the_body() {
    let url = "suggest_field=t&suggest_mode=popular&suggest_size=1&suggest_text=broun";
    let (_, answer) = search(url, Some(MATCHES)).await;
    assert_eq!(answer["hits"]["total"]["value"], 1, "{answer}");
    let suggested = &answer["suggest"];
    assert_eq!(suggested["t"][0]["options"][0]["text"], "brown", "{answer}");
    assert_eq!(suggested["x"], Value::Null);
}

#[rstest]
#[case::mode(
    "suggest_field=t&suggest_text=a&suggest_mode=x",
    "No enum constant org.opensearch.search.suggest.term.TermSuggestionBuilder.SuggestMode.X"
)]
#[case::size(
    "suggest_field=t&suggest_text=a&suggest_mode=always&suggest_size=0",
    "size must be positive"
)]
#[case::size_text(
    "suggest_field=t&suggest_size=x",
    "Failed to parse int parameter [suggest_size] with value [x]"
)]
#[case::field(
    "suggest_field=&suggest_text=a&suggest_mode=always",
    "suggestion field name is empty"
)]
#[case::alone(
    "suggest_text=a",
    "request [/{index}/_search] contains unrecognized parameter: [suggest_text] -> did you mean [suggest_field]?"
)]
#[case::took(
    "phase_took=x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::cancel(
    "cancel_after_time_interval=5",
    "failed to parse setting [cancel_after_time_interval] with value [5] as a time value: unit is missing or unrecognized"
)]
#[case::cancel_empty(
    "cancel_after_time_interval=",
    "failed to parse setting [cancel_after_time_interval] with value [] as a time value: unit is missing or unrecognized"
)]
#[tokio::test]
async fn a_wrong_value_is_refused(#[case] url: &str, #[case] reason: &str) {
    let (status, answer) = search(url, None).await;
    assert_eq!((status, &answer["error"]["reason"]), (400, &json!(reason)));
    assert_eq!(answer["error"]["type"], "illegal_argument_exception");
}

#[tokio::test]
async fn a_search_without_text_to_look_at_fails() {
    let (status, answer) = search("suggest_field=t&suggest_mode=always", None).await;
    let reason = &answer["error"]["failed_shards"][0]["reason"]["reason"];
    assert_eq!(
        (status, reason),
        (400, &json!("The required text option is missing"))
    );
}

#[rstest]
#[case::yes("phase_took=true", true)]
#[case::empty("phase_took", true)]
#[case::no("phase_took=false", false)]
#[case::in_time("cancel_after_time_interval=1m", false)]
#[case::no_limit("cancel_after_time_interval=-1", false)]
#[tokio::test]
async fn the_time_of_each_phase_is_shown(#[case] url: &str, #[case] shows: bool) {
    let (status, answer) = search(url, None).await;
    assert_eq!(status, 200, "{answer}");
    let expected = [
        "can_match",
        "dfs_pre_query",
        "dfs_query",
        "expand",
        "fetch",
        "query",
    ];
    let phases = answer["phase_took"].as_object().map(|phases| {
        assert!(phases.values().all(Value::is_u64), "{answer}");
        phases.keys().map(String::as_str).collect::<Vec<_>>()
    });
    assert_eq!(phases, shows.then(|| expected.to_vec()));
}

#[tokio::test]
async fn a_search_of_several_shows_its_phases() {
    let index = unique_name("suggested");
    assert!(put_index(&index, None).await.status().is_success());
    let body = "{\"phase_took\": true, \"cancel_after_time_interval\": 60000}\n{}\n{}\n{}\n";
    let answer = ok("POST", &format!("/{index}/_msearch"), Some(body)).await;
    delete_index_quietly(&index).await;
    let phases = |at: usize| &answer["responses"][at]["phase_took"];
    assert!(phases(0)["query"].is_u64(), "{answer}");
    assert_eq!(phases(1), &Value::Null);
}
