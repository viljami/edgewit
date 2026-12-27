//! `_msearch`, as OpenSearch 3.10.1 answers it: one answer and `status` per search, and the errors that refuse the
//! whole request. The use that motivated it: the latest reading of each sensor in one round trip.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/multi-search/>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// An index of readings: sensor `a` at 1 and 3, sensor `b` at 2.
async fn readings() -> String {
    let name = unique_name("msearch");
    let mapping = json!({"mappings": {"properties": {"sensor": {"type": "keyword"}, "at": {"type": "long"}}}});
    assert_eq!(
        put_index(&name, Some(&mapping)).await.status(),
        StatusCode::OK
    );
    for (id, sensor, at) in [("1", "a", 1), ("2", "b", 2), ("3", "a", 3)] {
        let body = json!({"sensor": sensor, "at": at}).to_string();
        let (status, _) = call(
            "PUT",
            &format!("/{name}/_doc/{id}?refresh=true"),
            Some(&body),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
    }
    name
}

/// Each answer's `status` and hit ids, or its error type.
fn summary(answer: &Value) -> Vec<Value> {
    answer["responses"]
        .as_array()
        .unwrap()
        .iter()
        .map(|response| match response["hits"]["hits"].as_array() {
            Some(hits) => json!({
                "status": response["status"],
                "total": response["hits"]["total"],
                "ids": hits.iter().map(|hit| hit["_id"].clone()).collect::<Vec<_>>(),
            }),
            None => json!({"status": response["status"], "error": response["error"]["type"]}),
        })
        .collect()
}

#[tokio::test]
async fn msearch_answers_each_search_with_its_status() {
    let name = readings().await;
    let latest = |sensor: &str| {
        json!({"query": {"term": {"sensor": sensor}}, "sort": [{"at": "desc"}], "size": 1})
            .to_string()
    };
    let body = format!(
        "{{}}\n{}\n{{\"index\":\"{name}\"}}\n{}\n{{\"index\":[\"{name}-missing\"]}}\n{{}}\n{{}}\n{}\n",
        latest("a"),
        latest("b"),
        json!({"query": {"term": {"at": "x"}}}),
    );
    let answer = ok("POST", &format!("/{name}/_msearch"), Some(&body)).await;
    assert!(answer["took"].is_u64(), "{answer}");
    let one = json!({"value": 1, "relation": "eq"});
    assert_eq!(
        summary(&answer),
        [
            json!({"status": 200, "total": {"value": 2, "relation": "eq"}, "ids": ["3"]}),
            json!({"status": 200, "total": one, "ids": ["2"]}),
            json!({"status": 404, "error": "index_not_found_exception"}),
            json!({"status": 400, "error": "search_phase_execution_exception"}),
        ]
    );
    let first = &answer["responses"][0];
    assert_eq!(
        first["hits"]["hits"][0]["_source"],
        json!({"sensor": "a", "at": 3})
    );
    assert_eq!(first["hits"]["hits"][0]["sort"], json!([3]));

    let aggs = format!(
        "{{\"index\":\"{name}\"}}\n{}\n",
        json!({"size": 0, "aggs": {"sensors": {"terms": {"field": "sensor"}}}})
    );
    let answer = ok("GET", "/_msearch", Some(&aggs)).await;
    let response = &answer["responses"][0];
    assert_eq!(response["status"], 200);
    assert_eq!(response["terminated_early"], true);
    assert_eq!(
        response["aggregations"]["sensors"]["buckets"],
        json!([{"key": "a", "doc_count": 2}, {"key": "b", "doc_count": 1}])
    );
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn msearch_refuses_a_request_it_cannot_read() {
    let name = readings().await;
    let path = format!("/{name}/_msearch");
    for (body, kind, reason) in [
        (
            "",
            "parse_exception",
            "request body or source parameter is required",
        ),
        (
            "{}\n{\"size\":0}",
            "illegal_argument_exception",
            "The msearch request must be terminated by a newline [\n]",
        ),
        (
            "{\"bogus\":1}\n{}\n",
            "illegal_argument_exception",
            "key [bogus] is not supported in the metadata section",
        ),
        (
            "{}\n{\"query\":{\"bogus\":{}}}\n",
            "parsing_exception",
            "unknown query [bogus]",
        ),
        (
            "\n",
            "action_request_validation_exception",
            "Validation Failed: 1: no requests added;",
        ),
        (
            "{}\n",
            "action_request_validation_exception",
            "Validation Failed: 1: no requests added;",
        ),
    ] {
        assert_eq!(
            refused("POST", &path, Some(body)).await,
            (400, kind.to_owned(), reason.to_owned()),
            "{body:?}"
        );
    }
    let (status, kind, reason) =
        refused("POST", &format!("{path}?bogus=1"), Some("{}\n{}\n")).await;
    assert_eq!((status, kind.as_str()), (400, "illegal_argument_exception"));
    assert!(
        reason.contains("unrecognized parameter: [bogus]"),
        "{reason}"
    );
    delete_index_quietly(&name).await;
}

/// One empty line may come first, and a header that names nothing may be written in three ways.
#[tokio::test]
async fn an_empty_line_and_an_empty_header_are_read() {
    let name = readings().await;
    let path = format!("/{name}/_msearch");
    for body in [
        "\n{}\n{\"size\":0}\n",
        "\n\n{\"size\":0}\n",
        "[]\n{\"size\":0}\n",
        "null\n{\"size\":0}\n",
    ] {
        let answer = ok("POST", &path, Some(body)).await;
        let statuses: Vec<_> = answer["responses"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|search| &search["status"])
            .collect();
        assert_eq!(statuses, [200], "{body:?}");
    }
    delete_index_quietly(&name).await;
}

/// What Grafana and Dashboards put in a header.
#[tokio::test]
async fn a_header_says_which_indices_may_be_missing() {
    let name = readings().await;
    let ids = "{\"_source\":false,\"sort\":\"at\"}";
    let headers = [
        json!({"index": format!("{name},{name}-x"), "ignore_unavailable": true}),
        json!({"index": format!("{name}-x"), "ignore_unavailable": "true"}),
        json!({"index": format!("{name}-x"), "ignore_unavailable": false}),
        json!({"index": format!("{name}-x*"), "allow_no_indices": false}),
        json!({"index": format!("{name}-x*")}),
    ];
    let lines = headers.iter().fold(String::new(), |lines, header| {
        format!("{lines}{header}\n{ids}\n")
    });
    let answer = ok("POST", "/_msearch", Some(&lines)).await;
    let nothing = json!({"status": 200, "total": {"value": 0, "relation": "eq"}, "ids": []});
    let missing = json!({"status": 404, "error": "index_not_found_exception"});
    assert_eq!(
        summary(&answer),
        [
            json!({"status": 200, "total": {"value": 3, "relation": "eq"}, "ids": ["1", "2", "3"]}),
            nothing.clone(),
            missing.clone(),
            missing,
            nothing,
        ]
    );
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn parameters_of_the_url_are_those_of_every_search() {
    let name = readings().await;
    let path = format!("/{name}/_msearch");
    let lines = "{}\n{\"size\":0}\n{}\n{\"size\":0,\"track_total_hits\":false}\n";
    let query =
        "rest_total_hits_as_int=true&search_type=dfs_query_then_fetch&max_concurrent_searches=1";
    let answer = ok("POST", &format!("{path}?{query}"), Some(lines)).await;
    assert_eq!(answer["responses"][0]["hits"]["total"], 3);
    assert_eq!(answer["responses"][1]["hits"]["total"], -1);

    for (query, header, body, reason) in [
        (
            "max_concurrent_searches=0",
            "{}",
            "{}",
            "maxConcurrentSearchRequests must be positive",
        ),
        ("search_type=x", "{}", "{}", "No search type for [x]"),
        (
            "",
            "{\"search_type\":\"x\"}",
            "{}",
            "No search type for [x]",
        ),
        (
            "",
            "{\"ignore_unavailable\":\"x\"}",
            "{}",
            "Could not convert [ignore_unavailable] to boolean",
        ),
        (
            "",
            "{\"request_cache\":1}",
            "{}",
            "Could not convert [request_cache] to boolean",
        ),
        (
            "rest_total_hits_as_int=true",
            "{}",
            "{\"track_total_hits\":5}",
            "[rest_total_hits_as_int] cannot be used if the tracking of total hits is not accurate, got 5",
        ),
    ] {
        let lines = format!("{header}\n{body}\n");
        assert_eq!(
            refused("POST", &format!("{path}?{query}"), Some(&lines)).await,
            (
                400,
                "illegal_argument_exception".to_owned(),
                reason.to_owned()
            )
        );
    }
    delete_index_quietly(&name).await;
}
