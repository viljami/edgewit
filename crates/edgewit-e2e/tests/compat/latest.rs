//! The latest document per group, as OpenSearch 3.10.1 answers it: the `top_hits` aggregation and field `collapse`.
//! <https://docs.opensearch.org/3.10/aggregations/metric/top-hits/>
//! <https://docs.opensearch.org/3.10/search-plugins/collapse-search/>

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// Readings: sensor `a` at 1 and 5, sensor `b` at 2.
async fn readings() -> String {
    let name = unique_name("latest");
    let mapping = json!({"mappings": {"properties": {"sensor": {"type": "keyword"}, "at": {"type": "long"}}}});
    assert_eq!(
        put_index(&name, Some(&mapping)).await.status(),
        StatusCode::OK
    );
    for (id, sensor, at) in [("1", "a", 1), ("2", "a", 5), ("3", "b", 2)] {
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

#[tokio::test]
async fn top_hits_gives_the_best_documents_of_each_bucket() {
    let name = readings().await;
    let body = json!({"size": 0, "aggs": {
        "sensors": {"terms": {"field": "sensor"}, "aggs": {
            "latest": {"top_hits": {"size": 1, "sort": [{"at": "desc"}], "_source": ["at"]}},
        }},
        "spans": {"histogram": {"field": "at", "interval": 3}, "aggs": {
            "first": {"top_hits": {"sort": ["at"], "_source": false}},
        }},
        "overall": {"top_hits": {"size": 2, "from": 1, "sort": [{"at": "asc"}]}},
    }});
    let answer = ok("POST", &format!("/{name}/_search"), Some(&body.to_string())).await;
    let aggs = &answer["aggregations"];
    let hit = |id: &str, source: Option<Value>, sort: i64| {
        let mut hit = json!({"_index": name, "_id": id, "_score": null, "sort": [sort]});
        if let Some(source) = source {
            hit["_source"] = source;
        }
        hit
    };
    let hits = |total: u64, hits: Vec<Value>| json!({"hits": {"total": {"value": total, "relation": "eq"}, "max_score": null, "hits": hits}});
    assert_eq!(
        aggs["sensors"]["buckets"],
        json!([
            {"key": "a", "doc_count": 2, "latest": hits(2, vec![hit("2", Some(json!({"at": 5})), 5)])},
            {"key": "b", "doc_count": 1, "latest": hits(1, vec![hit("3", Some(json!({"at": 2})), 2)])},
        ])
    );
    assert_eq!(
        aggs["spans"]["buckets"],
        json!([
            {"key": 0.0, "doc_count": 2, "first": hits(2, vec![hit("1", None, 1), hit("3", None, 2)])},
            {"key": 3.0, "doc_count": 1, "first": hits(1, vec![hit("2", None, 5)])},
        ])
    );
    assert_eq!(
        aggs["overall"],
        hits(
            3,
            vec![
                hit("3", Some(json!({"sensor": "b", "at": 2})), 2),
                hit("2", Some(json!({"sensor": "a", "at": 5})), 5),
            ]
        )
    );

    let bogus = json!({"size": 0, "aggs": {"t": {"top_hits": {"bogus": 1}}}}).to_string();
    let (status, kind, reason) = refused("POST", &format!("/{name}/_search"), Some(&bogus)).await;
    assert_eq!(
        (status, kind.as_str(), reason.as_str()),
        (
            400,
            "parsing_exception",
            "Unknown key for a VALUE_NUMBER in [bogus]."
        )
    );
    let nested = json!({"size": 0, "aggs": {"t": {"top_hits": {}, "aggs": {"m": {"max": {"field": "at"}}}}}}).to_string();
    assert_eq!(
        refused("POST", &format!("/{name}/_search"), Some(&nested)).await,
        (
            500,
            "aggregation_initialization_exception".to_owned(),
            "Aggregator [t] of type [top_hits] cannot accept sub-aggregations".to_owned()
        )
    );
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn collapse_keeps_the_best_hit_of_each_value() {
    let name = readings().await;
    let path = format!("/{name}/_search");
    let body = json!({
        "collapse": {"field": "sensor", "inner_hits": {"name": "all", "size": 2, "sort": ["at"], "_source": false}},
        "sort": [{"at": "desc"}],
        "_source": false,
    });
    let answer = ok("POST", &path, Some(&body.to_string())).await;
    let inner = |ids: &[(&str, i64)]| {
        json!({"all": {"hits": {
            "total": {"value": ids.len(), "relation": "eq"},
            "max_score": null,
            "hits": ids.iter().map(|(id, at)| json!({"_index": name, "_id": id, "_score": null, "sort": [at]}))
                .collect::<Vec<_>>(),
        }}})
    };
    assert_eq!(
        answer["hits"],
        json!({
            "total": {"value": 3, "relation": "eq"},
            "max_score": null,
            "hits": [
                {"_index": name, "_id": "2", "_score": null, "fields": {"sensor": ["a"]}, "sort": [5],
                 "inner_hits": inner(&[("1", 1), ("2", 5)])},
                {"_index": name, "_id": "3", "_score": null, "fields": {"sensor": ["b"]}, "sort": [2],
                 "inner_hits": inner(&[("3", 2)])},
            ],
        })
    );
    let paged = json!({"collapse": {"field": "sensor"}, "sort": ["at"], "from": 1, "size": 1, "_source": false});
    let answer = ok("POST", &path, Some(&paged.to_string())).await;
    assert_eq!(
        answer["hits"]["hits"],
        json!([{"_index": name, "_id": "3", "_score": null, "fields": {"sensor": ["b"]}, "sort": [2]}])
    );

    let missing = json!({"collapse": {"field": "nope"}}).to_string();
    let (status, kind, _) = refused("POST", &path, Some(&missing)).await;
    assert_eq!(
        (status, kind.as_str()),
        (400, "search_phase_execution_exception")
    );
    let (_, answer) = call("POST", &path, Some(&missing)).await;
    assert_eq!(
        answer["error"]["root_cause"][0]["reason"],
        "no mapping found for `nope` in order to collapse on"
    );
    let unknown = json!({"collapse": {"bogus": "sensor"}}).to_string();
    assert_eq!(
        refused("POST", &path, Some(&unknown)).await,
        (
            400,
            "x_content_parse_exception".to_owned(),
            "[1:14] [collapse] unknown field [bogus]".to_owned()
        )
    );
    delete_index_quietly(&name).await;
}
