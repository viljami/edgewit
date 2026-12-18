//! Grafana's OpenSearch data source against Edgewit, end to end (M11): a real Grafana in Docker, with the plugin
//! release from GitHub, connects to `EDGEWIT_URL` and runs its dashboard, Explore and alerting queries through its own
//! backend. Needs Docker and a Grafana that reaches `EDGEWIT_URL` over the host network.
//!
//! `GRAFANA_IMAGE` overrides the image; `GRAFANA_PLUGIN_DIR`, a directory holding the unpacked plugin, replaces the
//! download for runs without access to GitHub.

#[path = "../common/logs.rs"]
mod logs;
mod stack;

use serde_json::{Value, json};

use logs::logs_index;
use stack::Grafana;

/// The panel queries a dashboard and Explore send, by name: the plugin's `metrics` and `bucketAggs` models.
fn panels() -> Vec<(&'static str, Value)> {
    let histogram = json!({"id": "2", "type": "date_histogram", "field": "@timestamp", "settings": {"interval": "auto"}});
    vec![
        (
            "count",
            json!({"query": "level:error", "metrics": [{"id": "1", "type": "count"}], "bucketAggs": [histogram]}),
        ),
        (
            "metrics",
            json!({"query": "*", "metrics": [
                {"id": "1", "type": "avg", "field": "latency"},
                {"id": "3", "type": "max", "field": "latency"},
                {"id": "4", "type": "cardinality", "field": "service"},
                {"id": "5", "type": "extended_stats", "field": "latency", "meta": {"std_deviation_bounds_upper": true}},
                {"id": "6", "type": "percentiles", "field": "latency", "settings": {"percents": ["50", "95"]}},
            ], "bucketAggs": [histogram]}),
        ),
        (
            "pipelines",
            json!({"query": "", "metrics": [
                {"id": "1", "type": "avg", "field": "latency"},
                {"id": "3", "type": "derivative", "pipelineAgg": "1", "field": "1"},
                {"id": "4", "type": "cumulative_sum", "pipelineAgg": "1", "field": "1"},
                {"id": "5", "type": "moving_avg", "pipelineAgg": "1", "field": "1", "settings": {"model": "simple", "window": "5"}},
                {"id": "6", "type": "moving_fn", "pipelineAgg": "1", "field": "1", "settings": {"window": "5", "script": "MovingFunctions.unweightedAvg(values)"}},
                {"id": "7", "type": "bucket_script", "pipelineVariables": [{"name": "var1", "pipelineAgg": "1"}], "settings": {"script": "params.var1 * 2"}},
            ], "bucketAggs": [histogram]}),
        ),
        (
            "terms",
            json!({"query": "", "metrics": [{"id": "1", "type": "count"}], "bucketAggs": [
                {"id": "3", "type": "terms", "field": "service", "settings": {"size": "10", "order": "desc", "orderBy": "_term", "min_doc_count": "1"}},
                histogram,
            ]}),
        ),
        (
            "terms_by_metric",
            json!({"query": "", "metrics": [{"id": "1", "type": "avg", "field": "latency"}], "bucketAggs": [
                {"id": "3", "type": "terms", "field": "level", "settings": {"size": "5", "order": "desc", "orderBy": "1"}},
            ]}),
        ),
        (
            "filters",
            json!({"query": "", "metrics": [{"id": "1", "type": "count"}], "bucketAggs": [
                {"id": "3", "type": "filters", "settings": {"filters": [{"query": "level:error", "label": "errors"}, {"query": "*", "label": "all"}]}},
                histogram,
            ]}),
        ),
        (
            "histogram",
            json!({"query": "", "metrics": [{"id": "1", "type": "count"}], "bucketAggs": [
                {"id": "2", "type": "histogram", "field": "latency", "settings": {"interval": "20", "min_doc_count": "0"}},
            ]}),
        ),
        (
            "raw_data",
            json!({"query": "service:b", "metrics": [{"id": "1", "type": "raw_data", "settings": {"size": "50"}}], "bucketAggs": []}),
        ),
        (
            "raw_document",
            json!({"query": "", "metrics": [{"id": "1", "type": "raw_document", "settings": {"size": "50"}}], "bucketAggs": []}),
        ),
        (
            "logs",
            json!({"query": "level:error", "luceneQueryType": "Logs", "metrics": [{"id": "1", "type": "logs"}], "bucketAggs": []}),
        ),
    ]
}

#[tokio::test]
async fn grafana_reads_edgewit_through_its_opensearch_data_source() {
    let index = logs_index("grafana").await;
    let grafana = Grafana::start(&index).await;

    let health = grafana.get("/api/datasources/uid/edgewit/health").await;
    assert_eq!(health["status"], "OK", "{health}");

    for (name, model) in panels() {
        let frames = grafana
            .query(&model)
            .await
            .unwrap_or_else(|err| panic!("{name}: {err}"));
        assert!(!frames.is_empty(), "{name}: no frames");
    }

    let errors = grafana.query(&panels()[0].1).await.unwrap();
    let counted: f64 = frames_values(&errors, 1)
        .iter()
        .filter_map(Value::as_f64)
        .sum();
    assert!(
        (counted - 2.0).abs() < f64::EPSILON,
        "two error lines: {errors:?}"
    );
    let logs = grafana.query(&panels()[9].1).await.unwrap();
    assert_eq!(
        frames_values(&logs, 0).len(),
        2,
        "two error lines in the logs frame: {logs:?}"
    );

    let alert = grafana.evaluate_alert(&panels()[0].1).await;
    assert!(
        (alert - 2.0).abs() < f64::EPSILON,
        "the alert rule sums the error counts: {alert}"
    );

    grafana.stop().await;
    logs::delete_index(&index).await;
}

/// The values of field `column` of every frame, concatenated.
fn frames_values(frames: &[Value], column: usize) -> Vec<Value> {
    frames
        .iter()
        .flat_map(|frame| {
            frame["data"]["values"][column]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .collect()
}
