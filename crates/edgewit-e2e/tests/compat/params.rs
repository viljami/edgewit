//! Query parameters of the index routes: OpenSearch's timeout parameters are accepted, `?pretty` works, and an
//! unknown parameter is OpenSearch's 400.
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/create-index/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/delete-index/>

use reqwest::{Method, StatusCode};
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    index::{delete_index_quietly, unique_name},
    response::get,
};
use edgewit_e2e::base_url;

async fn put_green(path_and_query: &str) -> (StatusCode, Value) {
    let response = reqwest::Client::new()
        .put(format!("{}{path_and_query}", base_url()))
        .json(&json!({"settings": {"number_of_replicas": 0}}))
        .send()
        .await
        .unwrap();
    let status = response.status();
    (status, response.json().await.unwrap())
}

#[tokio::test]
async fn index_routes_accept_timeouts_and_pretty() {
    let name = unique_name("params");

    let created = put_green(&format!(
        "/{name}?timeout=30s&cluster_manager_timeout=30s&wait_for_active_shards=1"
    ))
    .await;
    let deleted = reqwest::Client::new()
        .delete(format!(
            "{}/{name}?timeout=30s&cluster_manager_timeout=30s",
            base_url()
        ))
        .send()
        .await
        .unwrap();
    let deleted = (deleted.status(), deleted.json::<Value>().await.unwrap());
    let recreated = put_green(&format!("/{name}")).await;
    let pretty = get(&format!("/{name}?pretty")).await;
    let pretty = (pretty.status(), pretty.text().await.unwrap());

    delete_index_quietly(&name).await;
    assert_eq!(created.0, StatusCode::OK, "{}", created.1);
    assert_eq!(created.1["acknowledged"], true);
    assert_eq!(deleted, (StatusCode::OK, json!({"acknowledged": true})));
    assert_eq!(recreated.0, StatusCode::OK, "{}", recreated.1);
    assert_eq!(pretty.0, StatusCode::OK);
    assert!(pretty.1.lines().count() > 1, "{}", pretty.1);
    let parsed: Value = serde_json::from_str(&pretty.1).expect("pretty body is JSON");
    assert!(parsed.get(&name).is_some(), "{parsed}");
}

#[tokio::test]
async fn get_index_rejects_unknown_parameter() {
    let name = unique_name("params-unknown");
    let (status, body) = put_green(&format!("/{name}")).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let response = get(&format!("/{name}?foo=bar")).await;
    let status = response.status();
    let body: Value = response.json().await.unwrap();

    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(body["error"]["type"], "illegal_argument_exception");
    assert_eq!(
        body["error"]["reason"],
        format!("request [/{name}] contains unrecognized parameter: [foo]")
    );
}

/// Every change the cluster manager makes takes its timeout, by its present name and by its old one.
/// <https://docs.opensearch.org/3.10/api-reference/index-apis/put-mapping/>
#[rstest]
#[case::create_index(Method::PUT, "/{name}-new", json!({}))]
#[case::delete_index(Method::DELETE, "/{name}", json!({}))]
#[case::mapping(Method::PUT, "/{name}/_mapping", json!({"properties": {"a": {"type": "long"}}}))]
#[case::settings(Method::PUT, "/{name}/_settings", json!({"index": {"number_of_replicas": 0}}))]
#[case::alias(Method::PUT, "/{name}/_alias/{name}-alias", json!({}))]
#[case::aliases(Method::POST, "/_aliases", json!({"actions": [{"add": {"index": "{name}", "alias": "{name}-alias"}}]}))]
#[case::close(Method::POST, "/{name}/_close", json!({}))]
#[case::open(Method::POST, "/{name}/_open", json!({}))]
#[case::index_template(Method::PUT, "/_index_template/{name}", json!({"index_patterns": ["{name}-t*"]}))]
#[case::component_template(Method::PUT, "/_component_template/{name}", json!({"template": {}}))]
#[case::pipeline(Method::PUT, "/_ingest/pipeline/{name}", json!({"processors": []}))]
#[case::cluster_settings(Method::PUT, "/_cluster/settings", json!({"transient": {"cluster.max_shards_per_node": null}}))]
#[tokio::test]
async fn changes_take_the_cluster_manager_timeout(
    #[case] method: Method,
    #[case] path: &str,
    #[case] body: Value,
) {
    let name = unique_name("manager-timeout");
    let named = |text: &str| text.replace("{name}", &name);
    let (path, body) = (named(path), named(&body.to_string()));
    let mut answers = Vec::new();
    for query in [
        "cluster_manager_timeout=30s",
        "master_timeout=30s",
        "cluster_manager_timeout=soon",
        "cluster_manager_timeout=1s&master_timeout=1s",
    ] {
        // Each change is made anew.
        delete_index_quietly(&format!("{name}-new")).await;
        put_green(&format!("/{name}")).await;
        let response = reqwest::Client::new()
            .request(method.clone(), format!("{}{path}?{query}", base_url()))
            .header("content-type", "application/json")
            .body(body.clone())
            .send()
            .await
            .unwrap();
        answers.push((response.status(), response.json::<Value>().await.unwrap()));
    }

    for index in [format!("{name}-new"), name.clone()] {
        delete_index_quietly(&index).await;
    }
    for path in ["_index_template", "_component_template", "_ingest/pipeline"] {
        let path = format!("{}/{path}/{name}", base_url());
        reqwest::Client::new().delete(path).send().await.unwrap();
    }
    let error = |kind: &str, reason: &str| {
        let cause = json!({"type": kind, "reason": reason});
        let error = json!({"root_cause": [cause], "type": kind, "reason": reason});
        (
            StatusCode::BAD_REQUEST,
            json!({"error": error, "status": 400}),
        )
    };
    for (status, answer) in &answers[..2] {
        assert_eq!(*status, StatusCode::OK, "{answer}");
        assert_eq!(answer["acknowledged"], true, "{answer}");
    }
    assert_eq!(
        answers[2..],
        [
            error(
                "illegal_argument_exception",
                "failed to parse setting [cluster_manager_timeout] with value [soon] as a time value: unit is missing \
                 or unrecognized"
            ),
            error(
                "parse_exception",
                "Please only use one of the request parameters [master_timeout, cluster_manager_timeout]."
            ),
        ]
    );
}

/// What a node reads from the cluster manager in OpenSearch takes its timeout too.
#[rstest]
#[case::index("/{name}")]
#[case::mapping("/{name}/_mapping")]
#[case::every_mapping("/_mapping")]
#[case::settings("/{name}/_settings")]
#[case::settings_by_name("/{name}/_settings/index.number*")]
#[case::alias("/_alias")]
#[case::alias_of_index("/{name}/_alias")]
#[case::index_templates("/_index_template")]
#[case::component_templates("/_component_template")]
#[case::pipelines("/_ingest/pipeline")]
#[case::health("/_cluster/health")]
#[case::state("/_cluster/state/version")]
#[case::cluster_settings("/_cluster/settings")]
#[case::repositories("/_snapshot")]
#[case::cat_indices("/_cat/indices")]
#[case::cat_shards("/_cat/shards")]
#[case::cat_nodes("/_cat/nodes")]
#[case::cat_segments("/_cat/segments")]
#[tokio::test]
async fn reads_take_the_cluster_manager_timeout(#[case] path: &str) {
    let name = unique_name("manager-timeout-read");
    put_green(&format!("/{name}")).await;
    let path = path.replace("{name}", &name);
    let mut statuses = Vec::new();
    let mut reasons = Vec::new();
    for query in [
        "cluster_manager_timeout=30s",
        "master_timeout=30s",
        "master_timeout=soon",
        "cluster_manager_timeout=1s&master_timeout=1s",
    ] {
        let url = format!("{}{path}?{query}", base_url());
        let response = reqwest::get(url).await.unwrap();
        statuses.push(response.status().as_u16());
        let answer: Value = response.json().await.unwrap_or_default();
        reasons.push(answer["error"]["reason"].clone());
    }

    delete_index_quietly(&name).await;
    assert_eq!(statuses, [200, 200, 400, 400], "{reasons:?}");
    assert_eq!(
        reasons[2..],
        [
            "failed to parse setting [master_timeout] with value [soon] as a time value: unit is missing or \
             unrecognized",
            "Please only use one of the request parameters [master_timeout, cluster_manager_timeout]."
        ]
    );
}

/// `M` is a month where a calendar is meant, so no length of time.
#[rstest]
#[case::scroll("/{name}/_search?scroll=1M", "{}", "scroll")]
#[case::timeout("/{name}/_search", r#"{"timeout": "1M"}"#, "timeout")]
#[case::keep_alive("/{name}/_search/point_in_time?keep_alive=1M", "", "keep_alive")]
#[tokio::test]
async fn a_month_is_no_time(#[case] path: &str, #[case] body: &str, #[case] parameter: &str) {
    let name = unique_name("a-month");
    put_green(&format!("/{name}")).await;
    let path = path.replace("{name}", &name);
    let body = Some(body).filter(|body| !body.is_empty());
    let (status, refused) = crate::call::call("POST", &path, body).await;
    let minute = path.replace("1M", "1m");
    let body = body.map(|body| body.replace("1M", "1m"));
    let (taken, _) = crate::call::call("POST", &minute, body.as_deref()).await;

    delete_index_quietly(&name).await;
    assert_eq!((status.as_u16(), taken.as_u16()), (400, 200));
    let reason = format!(
        "failed to parse setting [{parameter}] with value [1M] as a time value: unit is missing or unrecognized"
    );
    assert_eq!(refused["error"]["reason"], reason);
}
