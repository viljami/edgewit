//! Rollup jobs (ADR 0013) in a cluster: the manager runs them, over shards on any node.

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

/// While a job runs, the target's replicas start, which changes the cluster state. The manager has to follow, or its own
/// copy of the target cannot take the job's documents.
#[tokio::test(flavor = "multi_thread")]
async fn a_job_does_not_keep_the_manager_from_following_the_cluster_state() {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    let mapping =
        r#"{"mappings": {"properties": {"at": {"type": "date"}, "value": {"type": "long"}}}}"#;
    cluster
        .call(at, Method::PUT, "/readings", Some(mapping))
        .await;
    let mut lines = String::new();
    for n in 0..300 {
        lines.push_str("{\"index\":{}}\n");
        let at = n * 3_600_000;
        lines.push_str(&json!({"at": at, "value": n}).to_string());
        lines.push('\n');
    }
    cluster
        .call(
            at,
            Method::POST,
            "/readings/_bulk?refresh=true",
            Some(&lines),
        )
        .await;

    for n in 0..JOBS {
        let started = Instant::now();
        let path = format!("/_plugins/_rollup/jobs/job-{n}");
        let (status, answer) = cluster
            .call(
                at,
                Method::PUT,
                &path,
                Some(&job(&format!("hourly-{n}")).to_string()),
            )
            .await;
        assert!(status.is_success(), "{answer}");
        cluster
            .wait(at, &format!("{path}/_explain"), |answer| {
                answer[format!("job-{n}")]["rollup_metadata"]["status"] == "finished"
            })
            .await;
        assert!(started.elapsed() < Duration::from_secs(20), "job {n}");
    }
}
