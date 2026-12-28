//! Rollup jobs (ADRs 0013 and 0393) in a cluster: the manager runs them, over shards on any node.

use std::time::Duration;

use http::Method;
use serde_json::{Value, json};
use tokio::time::Instant;

use super::Cluster;

/// How many jobs run. Whether the manager holds the target's primary, a replica that is just being started or none
/// changes from one target to the next.
const JOBS: usize = 3;

/// A job that writes 300 documents, a page of ten buckets at a time.
fn job(target: &str) -> Value {
    json!({"rollup": {
        "source_index": "readings", "target_index": target, "description": "hourly",
        "schedule": {"interval": {"period": 1, "unit": "Seconds"}}, "page_size": 10, "continuous": false,
        "dimensions": [{"date_histogram": {"source_field": "at", "fixed_interval": "1h"}}],
        "metrics": [{"source_field": "value", "metrics": [{"sum": {}}]}]}})
}

/// 300 hourly readings of three sensors, each with the day of its week.
async fn readings(cluster: &Cluster) {
    let at = cluster.node("c1");
    let mapping = json!({"mappings": {"properties": {
        "at": {"type": "date"}, "sensor": {"type": "keyword"}, "value": {"type": "long"}, "day": {"type": "long"}
    }}});
    let mapping = mapping.to_string();
    let (status, answer) = cluster
        .call(at, Method::PUT, "/readings", Some(&mapping))
        .await;
    assert!(status.is_success(), "{answer}");
    let lines = (0..300).map(|n| {
        let reading = json!({"at": n * 3_600_000, "sensor": format!("s{}", n % 3), "value": n, "day": n / 24 % 7});
        format!("{{\"index\":{{}}}}\n{reading}\n")
    });
    let lines = lines.collect::<Vec<_>>().concat();
    let path = "/readings/_bulk?refresh=true";
    let (_, answer) = cluster.call(at, Method::POST, path, Some(&lines)).await;
    assert_eq!(answer["errors"], false, "{answer}");
}

/// Makes the job `id` and waits until it has finished.
async fn run(cluster: &Cluster, at: usize, id: &str, job: &Value) {
    let path = format!("/_plugins/_rollup/jobs/{id}");
    let (status, answer) = cluster
        .call(at, Method::PUT, &path, Some(&job.to_string()))
        .await;
    assert!(status.is_success(), "{answer}");
    cluster
        .wait(at, &format!("{path}/_explain"), |answer| {
            answer[id]["rollup_metadata"]["status"] == "finished"
        })
        .await;
}

/// While a job runs, the target's replicas start, which changes the cluster state. The manager has to follow, or its own
/// copy of the target cannot take the job's documents.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_does_not_keep_the_manager_from_following_the_cluster_state() {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    readings(&cluster).await;
    for n in 0..JOBS {
        let started = Instant::now();
        run(
            &cluster,
            at,
            &format!("job-{n}"),
            &job(&format!("hourly-{n}")),
        )
        .await;
        assert!(started.elapsed() < Duration::from_secs(20), "job {n}");
    }
}

/// The shards of the target are on several nodes. Each node counts the readings, not the summaries.
#[tokio::test(flavor = "multi_thread")]
async fn every_node_searches_the_summaries_of_all() {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    readings(&cluster).await;
    let mut daily = job("daily");
    let settings = json!({"index.number_of_shards": 3, "index.number_of_replicas": 0});
    daily["rollup"]["target_index_settings"] = settings;
    daily["rollup"]["routing_field"] = json!("sensor");
    daily["rollup"]["dimensions"] = json!([
        {"date_histogram": {"source_field": "at", "fixed_interval": "1d", "timezone": "Europe/Helsinki"}},
        {"terms": {"source_field": "sensor"}}
    ]);
    daily["rollup"]["metrics"] = json!([
        {"source_field": "value", "metrics": [{"avg": {}}, {"max": {}}]},
        {"source_field": "day", "metrics": [{"cardinality": {}}]}
    ]);
    run(&cluster, at, "daily", &daily).await;
    let green = "/_cluster/health/daily?wait_for_status=green";
    cluster.call(at, Method::GET, green, None).await;
    cluster
        .call(at, Method::POST, "/daily/_refresh", None)
        .await;

    let body = json!({"size": 0, "aggs": {"sensors": {"terms": {"field": "sensor"}, "aggs": {
        "mean": {"avg": {"field": "value"}}, "most": {"max": {"field": "value"}}, "days": {"cardinality": {"field": "day"}}
    }}}});
    let bucket = |sensor: &str, mean: f64, most: f64| json!({"key": sensor, "doc_count": 100, "mean": {"value": mean}, "most": {"value": most}, "days": {"value": 7}});
    let expected = json!([
        bucket("s0", 148.5, 297.0),
        bucket("s1", 149.5, 298.0),
        bucket("s2", 150.5, 299.0)
    ]);
    for node in ["c1", "n1", "n2", "n3"] {
        for searched in ["/readings/_search", "/daily/_search"] {
            let (_, answer) = cluster
                .call(
                    cluster.node(node),
                    Method::POST,
                    searched,
                    Some(&body.to_string()),
                )
                .await;
            let found = &answer["aggregations"]["sensors"]["buckets"];
            assert_eq!(found, &expected, "{node} {searched}: {answer}");
        }
    }
}

/// ADR 0448.
#[tokio::test(flavor = "multi_thread")]
async fn no_job_runs_while_a_setting_says_so() {
    let cluster = Cluster::start().await;
    readings(&cluster).await;
    let at = cluster.node("c1");
    let set = async |is_on: Value| {
        let body = json!({"transient": {"plugins.rollup.enabled": is_on}}).to_string();
        let path = "/_cluster/settings";
        let (status, answer) = cluster.call(at, Method::PUT, path, Some(&body)).await;
        assert!(status.is_success(), "{answer}");
    };
    set(json!(false)).await;
    let path = "/_plugins/_rollup/jobs/off";
    let body = job("off-sums").to_string();
    let (status, answer) = cluster.call(at, Method::PUT, path, Some(&body)).await;
    assert!(status.is_success(), "{answer}");
    // Three times as long as the job waits.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let (status, answer) = cluster.call(at, Method::HEAD, "/off-sums", None).await;
    assert_eq!(status, 404, "{answer}");
    set(Value::Null).await;
    let explain = format!("{path}/_explain");
    cluster
        .wait(at, &explain, |answer| {
            answer["off"]["rollup_metadata"]["status"] == "finished"
        })
        .await;
}
