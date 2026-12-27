//! The Search Relevance Workbench (ADR 0348) on a node, where it does something else than OpenSearch or where a test
//! against OpenSearch cannot look. The compat tests compare the rest.

use axum::http::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use setup::{API, App, app};

mod models;
mod schedules;
mod setup;
mod ubi;

const BY_NAME: &str = r#"{"query": {"match": {"name": "%queryText%"}}}"#;

#[rstest]
#[case::no_queries("query_sets", json!({"name": "a"}), "querySetQueries must be a list")]
#[case::a_query_that_is_a_text(
    "query_sets", json!({"name": "a", "querySetQueries": ["b"]}), "querySetQueries must be a list of objects"
)]
#[case::a_name_that_is_a_number("query_sets", json!({"name": 5}), "Invalid name: Field 'name' must be a string")]
#[case::no_search("search_configurations", json!({"name": "a", "index": "shop"}), "query is required")]
#[case::no_places("judgments", json!({"name": "a", "type": "UBI_JUDGMENT"}), "maxRank is required for UBI_JUDGMENT")]
#[case::places_as_text(
    "judgments", json!({"name": "a", "type": "UBI_JUDGMENT", "maxRank": "3"}), "[maxRank] must be a whole number"
)]
#[case::no_size("experiments", json!({"type": "PAIRWISE_COMPARISON"}), "size is required")]
#[case::a_size_below_zero("experiments", json!({"type": "PAIRWISE_COMPARISON", "size": -1}), "size is required")]
#[tokio::test]
async fn values_that_opensearch_fails_on_are_refused(
    #[future(awt)] app: App,
    #[case] things: &str,
    #[case] body: Value,
    #[case] reason: &str,
) {
    let (status, answer) = app.call(&format!("PUT {API}/{things}"), Some(body)).await;
    let error = &answer["error"]["reason"];
    let said = answer.as_str().or(error.as_str());
    assert_eq!((status, said), (StatusCode::BAD_REQUEST, Some(reason)));
}

#[rstest]
#[tokio::test]
async fn ratings_that_are_missing_are_an_error(#[future(awt)] app: App) {
    let judgment = json!({"name": "a", "type": "IMPORT_JUDGMENT"});
    let id = app.put("judgments", judgment).await;
    let judgment = app.done(&format!("judgments/{id}")).await;
    assert_eq!(judgment["status"], "ERROR");
}

#[rstest]
#[tokio::test]
async fn a_comparison_with_a_search_that_cannot_be_read_ends(#[future(awt)] app: App) {
    let experiment = json!({
        "type": "PAIRWISE_COMPARISON", "size": 3, "querySetId": app.set(&["hat"]).await,
        "searchConfigurationList": [app.configuration("zz").await, app.configuration(BY_NAME).await],
    });
    let id = app.put("experiments", experiment).await;
    let experiment = app.done(&format!("experiments/{id}")).await;
    assert_eq!(
        (&experiment["status"], &experiment["results"]),
        (
            &json!("ERROR"),
            &json!([{"error": "Failed to build search request"}])
        )
    );
}

#[rstest]
#[tokio::test]
async fn the_pipeline_of_a_configuration_is_used(#[future(awt)] app: App) {
    let only_shoes =
        json!({"request_processors": [{"filter_query": {"query": {"match": {"name": "shoe"}}}}]});
    app.ok("PUT /_search/pipeline/shoes", Some(only_shoes))
        .await;
    let all = json!({"name": "a", "index": "shop", "query": r#"{"query": {"match_all": {}}}"#, "searchPipeline": "shoes"});
    let experiment = json!({
        "type": "PAIRWISE_COMPARISON", "size": 3, "querySetId": app.set(&["hat"]).await,
        "searchConfigurationList": [app.put("search_configurations", all).await, app.configuration(BY_NAME).await],
    });
    let id = app.put("experiments", experiment).await;
    let experiment = app.done(&format!("experiments/{id}")).await;
    let found = [0, 1].map(|at| &experiment["results"][0]["snapshots"][at]["docIds"]);
    assert_eq!(found, [&json!(["2"]), &json!(["1"])]);
}

#[rstest]
#[tokio::test]
async fn an_experiment_says_that_what_it_used_is_gone(#[future(awt)] app: App) {
    let set = app.set(&["hat"]).await;
    let experiment = json!({
        "type": "POINTWISE_EVALUATION", "size": 3, "querySetId": set,
        "searchConfigurationList": [app.configuration(BY_NAME).await],
    });
    let id = app.put("experiments", experiment).await;
    app.done(&format!("experiments/{id}")).await;
    let path = format!("DELETE /search-relevance-queryset/_doc/{set}?refresh=true");
    app.ok(&path, None).await;
    let path = format!("GET {API}/experiments/{id}/validate");
    let answer = app.ok(&path, None).await;
    assert_eq!(
        (&answer["status"], &answer["drifted_inputs"]),
        (&json!("DRIFTED"), &json!(["query_set"]))
    );
}

#[rstest]
#[tokio::test]
async fn an_experiment_that_runs_does_not_change(#[future(awt)] app: App) {
    let running = json!({"id": "x", "status": "PROCESSING", "name": "a"});
    // The index is there once an experiment was.
    let _ = app
        .call(&format!("DELETE {API}/experiments/none"), None)
        .await;
    let path = "PUT /.plugins-search-relevance-experiment/_doc/x?refresh=true";
    app.ok(path, Some(running)).await;
    let path = format!("PATCH {API}/experiments/x");
    let (status, _) = app.call(&path, Some(json!({"name": "b"}))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let answer = app
        .ok(&format!("GET {API}/experiments/x/validate"), None)
        .await;
    assert_eq!(answer["status"], "UNAVAILABLE");
    let (status, _) = app
        .call(
            &format!("PATCH {API}/experiments/none"),
            Some(json!({"name": "b"})),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[rstest]
#[tokio::test]
async fn the_settings_count_at_once(#[future(awt)] app: App) {
    let set = async |name: &str, value: Value| {
        let setting = json!({"persistent": {format!("plugins.search_relevance.{name}"): value}});
        app.ok("PUT /_cluster/settings", Some(setting)).await;
    };
    let path = format!("PUT {API}/query_sets");
    let queries = json!({"name": "a", "querySetQueries": [{"queryText": "a"}, {"queryText": "b"}]});
    set("query_set.maximum", json!(1)).await;
    let (status, _) = app.call(&path, Some(queries.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    set("query_set.maximum", json!(2)).await;
    app.ok(&path, Some(queries)).await;
    set("workbench_enabled", json!(false)).await;
    let refused = app.call(&format!("GET {API}/query_sets"), None).await;
    assert_eq!(
        refused,
        (
            StatusCode::FORBIDDEN,
            json!("Search Relevance Workbench is disabled")
        )
    );
}

#[rstest]
#[tokio::test]
async fn a_path_that_there_is_not(#[future(awt)] app: App) {
    for path in ["zork", "query_sets/a/validate", "experiments/a/b"] {
        let (status, _) = app.call(&format!("GET {API}/{path}"), None).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}");
    }
}
