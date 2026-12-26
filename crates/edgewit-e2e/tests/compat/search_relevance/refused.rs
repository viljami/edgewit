//! What the plugin refuses, most of it with a plain text.

use rstest::rstest;
use serde_json::{Value, json};

use super::{asked, configuration, query_set, shop};

/// The status, and the text or the reason of the error.
async fn refused(method: &str, path: &str, body: &Value) -> (u16, String) {
    let body = Some(body).filter(|body| !body.is_null());
    let (status, answer) = asked(method, path, body).await;
    let reason = match &answer {
        Value::String(text) => text,
        answer => answer["error"]["reason"].as_str().unwrap_or_default(),
    };
    (status.as_u16(), reason.to_owned())
}

#[rstest]
#[case::no_name(json!({"querySetQueries": []}), "Invalid name: Text cannot be null")]
#[case::an_empty_name(json!({"name": "", "querySetQueries": []}), "Invalid name: Text cannot be empty")]
#[case::a_tag(
    json!({"name": "a<b", "querySetQueries": []}),
    "Invalid name: Text contains invalid characters (quotes, backslashes, or HTML tags are not allowed)"
)]
#[case::a_long_name(
    json!({"name": "a".repeat(51), "querySetQueries": []}), "Invalid name: Text exceeds maximum length of 50 characters"
)]
#[case::a_long_description(
    json!({"name": "a", "description": "a".repeat(251), "querySetQueries": []}),
    "Invalid description: Text exceeds maximum length of 250 characters"
)]
#[case::a_sample(
    json!({"name": "a", "sampling": "topn", "querySetQueries": []}), "Support sampling as manual only. sampling: topn"
)]
#[case::a_query_without_text(json!({"name": "a", "querySetQueries": [{"x": 1}]}), "queryText is required")]
#[case::a_query_of_two_lines(
    json!({"name": "a", "querySetQueries": [{"queryText": "a\nb"}]}),
    "Invalid queryText: Text contains reserved characters (newline is not allowed in QuerySet values)"
)]
#[tokio::test]
async fn query_sets(#[case] set: Value, #[case] reason: &str) {
    assert_eq!(
        refused("PUT", "/query_sets", &set).await,
        (400, reason.to_owned())
    );
}

#[tokio::test]
async fn a_query_set_of_too_many_queries() {
    let queries = vec![json!({"queryText": "a"}); 1001];
    let set = json!({"name": "a", "querySetQueries": queries});
    let refused = refused("PUT", "/query_sets", &set).await;
    assert_eq!(refused, (403, "Query Set Limit Exceeded.".to_owned()));
}

#[rstest]
#[case::an_index_that_is_not_there(json!({"name": "a", "index": "nope", "query": "{}"}), "Index [nope] does not exist in the cluster")]
#[case::a_pattern(json!({"name": "a", "index": "srw-*", "query": "{}"}), "Index [srw-*] does not exist in the cluster")]
#[case::no_index(json!({"name": "a", "query": "{}"}), "Index [null] does not exist in the cluster")]
#[tokio::test]
async fn search_configurations(#[case] configuration: Value, #[case] reason: &str) {
    let refused = refused("PUT", "/search_configurations", &configuration).await;
    assert_eq!(refused, (400, reason.to_owned()));
}

#[rstest]
#[case::no_type(json!({"name": "a"}), "Invalid or missing judgment type")]
#[case::another_type(json!({"name": "a", "type": "X"}), "Invalid or missing judgment type")]
#[case::a_day_that_is_none(
    json!({"name": "a", "type": "UBI_JUDGMENT", "clickModel": "coec", "maxRank": 20, "startDate": "zz"}),
    "Invalid start date format: failed to parse date field [zz] with format [yyyy-MM-dd]"
)]
#[case::an_index_without_events(
    json!({"name": "a", "type": "UBI_JUDGMENT", "clickModel": "coec", "maxRank": 20, "ubiEventsIndex": "nope"}),
    "The UBI events index [nope] set by the 'ubiEventsIndex' parameter does not exist or is missing required UBI event fields (query_id, action_name, event_attributes.object.object_id). Ingest UBI events data into it, or set the 'ubiEventsIndex' parameter to an existing UBI events index."
)]
#[tokio::test]
async fn judgments(#[case] judgment: Value, #[case] reason: &str) {
    assert_eq!(
        refused("PUT", "/judgments", &judgment).await,
        (400, reason.to_owned())
    );
}

#[rstest]
#[case::no_type(json!({"size": 3}), "Invalid or missing experiment type")]
#[case::a_name_that_is_a_number(json!({"name": 7}), "Invalid name: Field 'name' must be a string")]
#[case::no_searches(json!({"type": "PAIRWISE_COMPARISON", "searchConfigurationList": []}), "searchConfigurationList cannot be null or empty")]
#[case::one_search_to_compare(json!({"type": "PAIRWISE_COMPARISON"}), "PAIRWISE_COMPARISON requires exactly 2 search configurations")]
#[case::the_same_search_twice(
    json!({"type": "PAIRWISE_COMPARISON", "searchConfigurationList": ["a", "a"]}),
    "PAIRWISE_COMPARISON requires distinct search configurations"
)]
#[case::two_searches_to_measure(
    json!({"type": "POINTWISE_EVALUATION", "searchConfigurationList": ["a", "b"]}),
    "POINTWISE_EVALUATION requires exactly 1 search configuration"
)]
#[case::two_searches_to_optimize(
    json!({"type": "HYBRID_OPTIMIZER", "searchConfigurationList": ["a", "b"]}),
    "HYBRID_OPTIMIZER requires exactly 1 search configuration"
)]
#[case::no_query_set(json!({"type": "POINTWISE_EVALUATION", "querySetId": null}), "QuerySet ID cannot be null or empty")]
#[case::a_query_set_that_is_not_there(json!({"type": "POINTWISE_EVALUATION", "querySetId": "nope"}), "QuerySet [nope] does not exist")]
#[case::a_search_that_is_not_there(
    json!({"type": "POINTWISE_EVALUATION", "searchConfigurationList": ["nope"]}), "SearchConfiguration [nope] does not exist"
)]
#[case::a_judgment_that_is_not_there(json!({"type": "POINTWISE_EVALUATION", "judgmentList": ["nope"]}), "Judgment [nope] does not exist")]
#[tokio::test]
async fn experiments(#[case] given: Value, #[case] reason: &str) {
    let mut experiment = json!({
        "querySetId": query_set(&["a"]).await, "searchConfigurationList": [configuration(&shop().await, "{}").await],
        "size": 3,
    });
    for (name, value) in given.as_object().expect("fields") {
        experiment[name] = value.clone();
    }
    assert_eq!(
        refused("PUT", "/experiments", &experiment).await,
        (400, reason.to_owned())
    );
}

#[tokio::test]
async fn a_change_of_an_experiment_without_anything_new() {
    let refused = refused("PATCH", "/experiments/some", &json!({"name": " "})).await;
    let reason = "At least one of 'name' or 'description' must be provided for update";
    assert_eq!(refused, (400, reason.to_owned()));
}

#[rstest]
#[case::a_missing_body("PUT", "/query_sets", 400, "request body is required")]
#[case::a_parameter(
    "GET",
    "/query_sets?x=1",
    400,
    "request [/_plugins/_search_relevance/query_sets] contains unrecognized parameter: [x]"
)]
#[case::an_experiment_that_is_not_there(
    "GET",
    "/experiments/nope/validate",
    404,
    "Document not found: nope"
)]
#[tokio::test]
async fn requests(
    #[case] method: &str,
    #[case] path: &str,
    #[case] status: u16,
    #[case] reason: &str,
) {
    let refused = refused(method, path, &Value::Null).await;
    assert_eq!(refused, (status, reason.to_owned()));
}

#[tokio::test]
async fn another_method() {
    let (status, answer) = asked("POST", "/experiments", Some(&json!({}))).await;
    assert_eq!(status.as_u16(), 405);
    let said = answer.to_string();
    assert!(said.contains("and method [POST], allowed: ["), "{answer}");
}
