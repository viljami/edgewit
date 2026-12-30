//! What each processor of a search pipeline did, as OpenSearch 3.10.1 tells it (ADR 0504): `verbose_pipeline` in one
//! search, and the counts of `_nodes/stats` over all.
//! <https://docs.opensearch.org/3.10/search-plugins/search-pipelines/debugging-search-pipeline/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, unique_name},
    stored_scripts::answers,
};

/// An index with three documents, and a pipeline of the same name.
async fn fish() -> String {
    let prefix = unique_name("verbose");
    let index = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {"m": {"type": "keyword"}, "n": {"type": "integer"}}},
    });
    ok("PUT", &format!("/{prefix}-a"), Some(&index.to_string())).await;
    for n in 1..4 {
        let document = json!({"m": "fish", "n": n, "csv": "a,b"}).to_string();
        let path = format!("/{prefix}-a/_doc/{n}?refresh=true");
        call("PUT", &path, Some(&document)).await;
    }
    let path = format!("/_search/pipeline/{prefix}-a");
    ok("PUT", &path, Some(&pipeline().to_string())).await;
    prefix
}

async fn clean(prefix: &str) {
    delete_index_quietly(&format!("{prefix}-a")).await;
    let _ = call("DELETE", &format!("/_search/pipeline/{prefix}-*"), None).await;
}

fn pipeline() -> Value {
    json!({
        "request_processors": [
            {"filter_query": {"tag": "above", "query": {"range": {"n": {"gt": 1}}}}},
            {"script": {"source": "ctx._source['size'] = 2"}},
        ],
        "response_processors": [
            {"rename_field": {"field": "m", "target_field": "name"}},
            {"split": {"tag": "list", "field": "csv", "separator": ","}},
            {"truncate_hits": {"target_size": 1}},
        ],
    })
}

/// A search for fish in the order of `n`, with `more`.
fn search(more: Value) -> Value {
    let mut body = json!({"query": {"term": {"m": "fish"}}, "sort": [{"n": {"order": "asc"}}]});
    let Value::Object(more) = more else {
        panic!("{more}");
    };
    body.as_object_mut().unwrap().extend(more);
    body
}

/// Leaves of `answer` the hits and what the processors did, without how long that took. OpenSearch shows a query with
/// every option that it could have, Edgewit as it was sent.
fn told(answer: &mut Value) {
    if let Some(results) = answer["processor_results"].as_array_mut() {
        for result in results {
            let result = result.as_object_mut().unwrap();
            assert!(result.remove("duration_millis").unwrap().is_u64());
            for data in ["input_data", "output_data"] {
                if let Some(search) = result.get_mut(data).and_then(Value::as_object_mut) {
                    search.remove("query");
                }
            }
        }
    }
    *answer =
        json!({"hits": answer["hits"]["hits"], "processor_results": answer["processor_results"]});
}

#[tokio::test]
async fn a_search_shows_what_each_processor_did() {
    let prefix = fish().await;
    let post = |path: &'static str, more: Value| ("POST", path, Some(search(more)));
    let failing = json!({
        "request_processors": [
            {"script": {"tag": "no", "source": "throw new Exception('no')"}},
            {"oversample": {"sample_factor": 2}},
        ],
        "response_processors": [
            {"rename_field": {"field": "zz", "target_field": "y"}},
            {"truncate_hits": {}},
        ],
    });
    let cut = json!({"response_processors": [{"truncate_hits": {"target_size": 1}}]});
    let mut shown = answers(
        &prefix,
        &[
            post(
                "/P-a/_search?search_pipeline=P-a&verbose_pipeline=true",
                json!({}),
            ),
            post(
                "/P-a/_search",
                json!({"search_pipeline": "P-a", "verbose_pipeline": true}),
            ),
            post(
                "/P-a/_search?verbose_pipeline",
                json!({"size": 1, "search_pipeline": cut}),
            ),
            post(
                "/P-a/_search?search_pipeline=P-a",
                json!({"verbose_pipeline": "true", "size": 1}),
            ),
            post(
                "/P-a/_search?search_pipeline=P-a&verbose_pipeline=false",
                json!({"verbose_pipeline": true}),
            ),
            post(
                "/P-a/_search",
                json!({"size": 1, "search_pipeline": failing, "verbose_pipeline": true}),
            ),
            post(
                "/P-a/_search",
                json!({"size": 1, "search_pipeline": {}, "verbose_pipeline": true}),
            ),
            post(
                "/P-a/_search?search_pipeline=P-a",
                json!({"query": {"term": {"m": "bird"}}, "verbose_pipeline": true}),
            ),
        ],
    )
    .await;
    for answer in &mut shown {
        told(&mut answer[2][1]);
    }
    clean(&prefix).await;
    assert_json_snapshot!(shown);
}

#[tokio::test]
async fn a_search_without_a_pipeline_has_nothing_to_show() {
    let prefix = fish().await;
    let post = |path: &'static str, more: Value| ("POST", path, Some(search(more)));
    let shown = answers(
        &prefix,
        &[
            post("/P-a/_search?verbose_pipeline=true", json!({})),
            post("/P-a/_search", json!({"verbose_pipeline": true})),
            post(
                "/P-a/_search?verbose_pipeline=true&search_pipeline=_none",
                json!({}),
            ),
            post("/P-a/_search?verbose_pipeline=zz", json!({})),
            post("/P-a/_search", json!({"verbose_pipeline": "zz"})),
        ],
    )
    .await;
    clean(&prefix).await;
    assert_json_snapshot!(shown);
}

#[tokio::test]
async fn a_node_counts_what_the_processors_of_a_pipeline_did() {
    let prefix = fish().await;
    let failing = json!({
        "request_processors": [{"script": {"tag": "no", "source": "throw new Exception('no')"}}],
        "response_processors": [{"rename_field": {"field": "zz", "target_field": "y", "ignore_failure": true}}],
    });
    let path = format!("/_search/pipeline/{prefix}-b");
    ok("PUT", &path, Some(&failing.to_string())).await;
    for (pipeline, times) in [("a", 2), ("b", 1)] {
        for _ in 0..times {
            let path = format!("/{prefix}-a/_search?search_pipeline={prefix}-{pipeline}");
            call("POST", &path, Some(&search(json!({})).to_string())).await;
        }
    }
    let answer = ok("GET", "/_nodes/stats/search_pipeline", None).await;
    clean(&prefix).await;
    let (_, node) = answer["nodes"].as_object().unwrap().iter().next().unwrap();
    let stats = &node["search_pipeline"];
    let names: Vec<_> = stats.as_object().unwrap().keys().collect();
    let pipelines = ["a", "b"].map(|name| stats["pipelines"][format!("{prefix}-{name}")].clone());
    let mut shown = json!({"names": names, "pipelines": pipelines});
    untimed(&mut shown);
    assert_json_snapshot!(shown);
}

/// Takes the times out of `counts`.
fn untimed(counts: &mut Value) {
    match counts {
        Value::Object(map) => {
            if let Some(time) = map.remove("time_in_millis") {
                assert!(time.is_u64());
            }
            map.values_mut().for_each(untimed);
        }
        Value::Array(list) => list.iter_mut().for_each(untimed),
        _ => {}
    }
}
