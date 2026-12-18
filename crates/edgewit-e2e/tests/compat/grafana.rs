//! What Grafana's OpenSearch data source sends, as OpenSearch 3.10.1 answers it (M11): the connection check
//! (`_field_caps`), the shard count (`_settings/{name}`), and its `_msearch` bodies for time series, pipelines,
//! filters, raw data and logs. The bodies are the plugin's own, recorded from Grafana 13.4 with plugin 2.34.
//! <https://grafana.com/docs/plugins/grafana-opensearch-datasource/latest/>

use std::fmt::Write;

use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// 2024-01-01T00:00:00Z.
pub(crate) const START: i64 = 1_704_067_200_000;
pub(crate) const MINUTE: i64 = 60_000;

/// Six log lines five minutes apart, so ten-minute buckets hold two each: latencies 10 and 30, 20 and 40, 50 and 60.
const LINES: [(i64, &str, &str, i64, &str); 6] = [
    (0, "info", "a", 10, "started"),
    (5, "error", "a", 30, "disk full"),
    (10, "info", "b", 20, "request served"),
    (15, "error", "b", 40, "timeout"),
    (20, "info", "a", 50, "request served"),
    (25, "warn", "b", 60, "slow request"),
];

/// A fresh one-shard index of [`LINES`], ids `1` to `6`.
pub(crate) async fn logs() -> String {
    let name = unique_name("grafana");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {
            "@timestamp": {"type": "date"},
            "level": {"type": "keyword"},
            "service": {"type": "keyword"},
            "latency": {"type": "long"},
            "message": {"type": "text"},
        }},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let mut bulk = String::new();
    for (n, (minutes, level, service, latency, message)) in LINES.iter().enumerate() {
        let doc = json!({
            "@timestamp": START + minutes * MINUTE, "level": level, "service": service, "latency": latency,
            "message": message,
        });
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{}\"}}}}\n{doc}", n + 1).unwrap();
    }
    let (status, answer) = call("POST", &format!("/{name}/_bulk?refresh=true"), Some(&bulk)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    name
}

/// Grafana's `_msearch` for one search body over `index`, and its one answer.
async fn grafana_search(index: &str, body: &Value) -> Value {
    let header =
        json!({"ignore_unavailable": true, "index": index, "search_type": "query_then_fetch"});
    let lines = format!("{header}\n{body}\n");
    let answer = ok(
        "POST",
        "/_msearch?max_concurrent_shard_requests=5",
        Some(&lines),
    )
    .await;
    let first = answer["responses"][0].clone();
    assert_eq!(first["status"], 200, "{first}");
    first
}

/// Grafana's time filter and query over the half hour of [`LINES`].
fn time_filtered(query: &str) -> Value {
    json!({"bool": {"filter": [
        {"range": {"@timestamp": {"format": "epoch_millis", "gte": START, "lte": START + 30 * MINUTE - 1}}},
        {"query_string": {"analyze_wildcard": true, "query": query}},
    ]}})
}

/// Grafana's ten-minute `date_histogram` with `aggs` in each bucket.
fn ten_minutes(aggs: &Value) -> Value {
    json!({
        "date_histogram": {
            "field": "@timestamp", "interval": "10m", "min_doc_count": 0, "format": "epoch_millis",
            "extended_bounds": {"min": START, "max": START + 30 * MINUTE - 1},
        },
        "aggs": aggs,
    })
}

fn close(value: &Value, expected: f64) -> bool {
    value
        .as_f64()
        .is_some_and(|value| (value - expected).abs() < 1e-9)
}

#[tokio::test]
async fn field_caps_lists_each_field_as_the_connection_check_reads_it() {
    let index = logs().await;

    let answer = ok("GET", &format!("/{index}/_field_caps?fields=*"), None).await;
    let lenient = ok(
        "GET",
        &format!("/{index},nope/_field_caps?fields=lat*&ignore_unavailable=true"),
        None,
    )
    .await;
    let refusal = refused("GET", &format!("/{index}/_field_caps"), None).await;

    delete_index_quietly(&index).await;
    assert_eq!(answer["indices"], json!([index]), "{answer}");
    let fields = &answer["fields"];
    assert_eq!(
        fields["@timestamp"],
        json!({"date": {"type": "date", "searchable": true, "aggregatable": true}})
    );
    assert_eq!(
        fields["level"],
        json!({"keyword": {"type": "keyword", "searchable": true, "aggregatable": true}})
    );
    assert_eq!(
        fields["latency"],
        json!({"long": {"type": "long", "searchable": true, "aggregatable": true}})
    );
    assert_eq!(
        fields["message"],
        json!({"text": {"type": "text", "searchable": true, "aggregatable": false}})
    );
    assert_eq!(fields["_id"]["_id"]["type"], "_id", "{answer}");
    assert_eq!(
        fields["_source"]["_source"]["searchable"], false,
        "{answer}"
    );
    assert_eq!(lenient["indices"], json!([index]), "{lenient}");
    assert_eq!(lenient["fields"].as_object().unwrap().len(), 1, "{lenient}");
    assert_eq!(refusal.0, 400, "{refusal:?}");
    assert_eq!(refusal.1, "illegal_argument_exception", "{refusal:?}");
}

#[tokio::test]
async fn named_settings_come_flat_or_nested() {
    let index = logs().await;

    let flat = ok(
        "GET",
        &format!("/{index}/_settings/index.number_of_shards?flat_settings=true"),
        None,
    )
    .await;
    let nested = ok(
        "GET",
        &format!("/{index}/_settings/index.number_of_*"),
        None,
    )
    .await;
    let none = ok(
        "GET",
        &format!("/{index}/_settings/index.no_such_setting"),
        None,
    )
    .await;

    delete_index_quietly(&index).await;
    assert_eq!(
        flat,
        json!({index.clone(): {"settings": {"index.number_of_shards": "1"}}})
    );
    assert_eq!(
        nested,
        json!({index.clone(): {"settings": {"index": {"number_of_replicas": "0", "number_of_shards": "1"}}}})
    );
    assert_eq!(none, json!({}));
}

#[tokio::test]
async fn time_series_metrics_with_extended_stats_and_string_percents() {
    let index = logs().await;
    let body = json!({
        "size": 0,
        "query": time_filtered("*"),
        "aggs": {"2": ten_minutes(&json!({
            "1": {"avg": {"field": "latency"}},
            "7": {"extended_stats": {"field": "latency"}},
            "8": {"percentiles": {"field": "latency", "percents": ["50", "95"]}},
        }))},
    });

    let answer = grafana_search(&index, &body).await;

    delete_index_quietly(&index).await;
    let buckets = answer["aggregations"]["2"]["buckets"].as_array().unwrap();
    let keys: Vec<i64> = buckets.iter().map(|b| b["key"].as_i64().unwrap()).collect();
    assert_eq!(
        keys,
        [START, START + 10 * MINUTE, START + 20 * MINUTE],
        "{answer}"
    );
    let averages: Vec<f64> = buckets
        .iter()
        .map(|b| b["1"]["value"].as_f64().unwrap())
        .collect();
    assert_eq!(averages, [20.0, 30.0, 55.0]);
    let stats = &buckets[0]["7"];
    assert_eq!(stats["count"], 2, "{stats}");
    assert!(close(&stats["sum_of_squares"], 1000.0), "{stats}");
    assert!(close(&stats["variance"], 100.0), "{stats}");
    assert!(close(&stats["variance_sampling"], 200.0), "{stats}");
    assert!(close(&stats["std_deviation"], 10.0), "{stats}");
    assert!(
        close(&stats["std_deviation_bounds"]["upper"], 40.0),
        "{stats}"
    );
    assert!(
        close(&stats["std_deviation_bounds"]["lower"], 0.0),
        "{stats}"
    );
    let percents = buckets[0]["8"]["values"].as_object().unwrap();
    assert_eq!(
        percents.keys().collect::<Vec<_>>(),
        ["50.0", "95.0"],
        "{answer}"
    );
}

#[tokio::test]
async fn pipeline_metrics_over_the_histogram() {
    let index = logs().await;
    let body = json!({
        "size": 0,
        "query": time_filtered("*"),
        "aggs": {"2": ten_minutes(&json!({
            "1": {"avg": {"field": "latency"}},
            "3": {"derivative": {"buckets_path": "1", "unit": "1m"}},
            "4": {"cumulative_sum": {"buckets_path": "_count"}},
            "5": {"moving_avg": {"buckets_path": "1", "model": "simple", "window": 5}},
            "6": {"moving_fn": {"buckets_path": "1", "window": 2, "script": "MovingFunctions.unweightedAvg(values)"}},
            "9": {"bucket_script": {"buckets_path": {"var1": "1"}, "script": "params.var1 * 2"}},
        }))},
    });

    let answer = grafana_search(&index, &body).await;

    delete_index_quietly(&index).await;
    let buckets = answer["aggregations"]["2"]["buckets"].as_array().unwrap();
    let column = |name: &str, field: &str| -> Vec<Value> {
        buckets.iter().map(|b| b[name][field].clone()).collect()
    };
    assert_eq!(
        column("3", "value"),
        [Value::Null, json!(10.0), json!(25.0)],
        "{answer}"
    );
    assert_eq!(
        column("3", "normalized_value"),
        [Value::Null, json!(1.0), json!(2.5)],
        "{answer}"
    );
    assert_eq!(
        column("4", "value"),
        [json!(2.0), json!(4.0), json!(6.0)],
        "{answer}"
    );
    assert_eq!(
        column("5", "value"),
        [Value::Null, json!(20.0), json!(25.0)],
        "{answer}"
    );
    assert_eq!(
        column("6", "value"),
        [Value::Null, json!(20.0), json!(25.0)],
        "{answer}"
    );
    assert_eq!(buckets[0]["6"], json!({"value": null}), "{answer}");
    assert_eq!(
        column("9", "value"),
        [json!(40.0), json!(60.0), json!(110.0)],
        "{answer}"
    );
}

#[tokio::test]
async fn filters_buckets_each_with_their_histogram() {
    let index = logs().await;
    let body = json!({
        "size": 0,
        "query": time_filtered("*"),
        "aggs": {"3": {
            "filters": {"filters": {
                "errors": {"query_string": {"query": "level:error", "analyze_wildcard": true}},
                "all": {"query_string": {"query": "*", "analyze_wildcard": true}},
            }},
            "aggs": {"2": ten_minutes(&json!({}))},
        }},
    });

    let answer = grafana_search(&index, &body).await;

    delete_index_quietly(&index).await;
    let buckets = answer["aggregations"]["3"]["buckets"].as_object().unwrap();
    assert_eq!(
        buckets.keys().collect::<Vec<_>>(),
        ["all", "errors"],
        "{answer}"
    );
    assert_eq!(buckets["all"]["doc_count"], 6, "{answer}");
    assert_eq!(buckets["errors"]["doc_count"], 2, "{answer}");
    let counts: Vec<&Value> = buckets["errors"]["2"]["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| &b["doc_count"])
        .collect();
    assert_eq!(counts, [1, 1, 0], "{answer}");
}

#[tokio::test]
async fn raw_data_and_logs_read_their_fields() {
    let index = logs().await;
    let raw_data = json!({
        "fields": [{"field": "@timestamp", "format": "strict_date_optional_time_nanos"}],
        "query": time_filtered("service:b"),
        "size": 2,
        "sort": [{"@timestamp": {"order": "desc", "unmapped_type": "boolean"}}, {"_doc": {"order": "desc"}}],
    });
    let logs_body = json!({
        "aggs": {"1": {"date_histogram": {
            "field": "@timestamp", "interval": "5s", "min_doc_count": 0, "format": "epoch_millis",
            "extended_bounds": {"min": START, "max": START + 30 * MINUTE - 1},
        }}},
        "docvalue_fields": ["@timestamp"],
        "fields": [{"field": "@timestamp", "format": "strict_date_optional_time_nanos"}],
        "query": time_filtered("level:error"),
        "size": 2,
        "sort": [{"@timestamp": {"order": "desc", "unmapped_type": "boolean"}}],
    });

    let raw = grafana_search(&index, &raw_data).await;
    let logged = grafana_search(&index, &logs_body).await;

    delete_index_quietly(&index).await;
    let hits = raw["hits"]["hits"].as_array().unwrap();
    assert_eq!(hits[0]["_id"], "6", "{raw}");
    assert_eq!(
        hits[0]["fields"],
        json!({"@timestamp": ["2024-01-01T00:25:00.000Z"]}),
        "{raw}"
    );
    assert_eq!(hits[0]["_source"]["message"], "slow request", "{raw}");
    let hits = logged["hits"]["hits"].as_array().unwrap();
    let ids: Vec<&Value> = hits.iter().map(|hit| &hit["_id"]).collect();
    assert_eq!(ids, ["4", "2"], "{logged}");
    assert_eq!(
        hits[1]["fields"],
        json!({"@timestamp": ["2024-01-01T00:05:00.000Z"]}),
        "{logged}"
    );
    let volume = logged["aggregations"]["1"]["buckets"].as_array().unwrap();
    assert_eq!(volume.len(), 360, "five-second buckets over half an hour");
    let errors: i64 = volume
        .iter()
        .map(|b| b["doc_count"].as_i64().unwrap())
        .sum();
    assert_eq!(errors, 2, "{logged}");
}
