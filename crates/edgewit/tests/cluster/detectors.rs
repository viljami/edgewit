//! Anomaly detectors in a cluster (ADR 0346): any node takes them, the manager runs them, the next manager goes on, and
//! each reads what its user may.

use std::time::{SystemTime, UNIX_EPOCH};

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, secured};

const API: &str = "/_plugins/_anomaly_detection/detectors";

fn seconds_now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    i64::try_from(since.expect("a time after 1970").as_secs()).expect("a time long before the end")
}

/// Creates `notes-beats` with one document of kirk and one of spock for each second from `from` to before `to`.
async fn beats(cluster: &Cluster, at: usize, (from, to): (i64, i64)) {
    let index = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 2},
        "mappings": {"properties": {
            "t": {"type": "date"}, "owner": {"type": "keyword"}, "v": {"type": "integer"}
        }}
    });
    let index = index.to_string();
    let (status, made) = cluster
        .call(at, Method::PUT, "/notes-beats", Some(&index))
        .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let mut lines = Vec::new();
    for second in from..to {
        for owner in ["kirk", "spock"] {
            lines.push(json!({"index": {}}).to_string());
            lines.push(
                json!({"t": second * 1000 + 100, "owner": owner, "v": second % 3}).to_string(),
            );
        }
    }
    let bulk = lines.join("\n") + "\n";
    let path = "/notes-beats/_bulk?refresh=true";
    let (_, answer) = cluster.call(at, Method::POST, path, Some(&bulk)).await;
    assert_eq!(answer["errors"], false, "{answer}");
}

/// A detector of how many documents there are in each second.
fn count(name: &str) -> String {
    let detector = json!({
        "name": name, "time_field": "t", "indices": ["notes-beats"],
        "feature_attributes": [{
            "feature_name": "count", "feature_enabled": true,
            "aggregation_query": {"count": {"value_count": {"field": "v"}}}
        }],
        "detection_interval": {"period": {"interval": 1, "unit": "Seconds"}}
    });
    detector.to_string()
}

async fn create(cluster: &Cluster, at: usize, name: &str) -> String {
    let (status, made) = cluster
        .call(at, Method::POST, API, Some(&count(name)))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    made["_id"].as_str().expect("an id").to_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_detector_reads_as_the_user_who_wrote_it() {
    let mut cluster = Cluster::start_as(secured::secured, Some(secured::login("admin"))).await;
    let follower = cluster.follower().await;
    let start = 1_750_000_000;
    beats(&cluster, follower, (start, start + 60)).await;

    // The admin's detector counts all documents, and kirk's the own ones.
    for (user, count) in [("admin", 2.0), ("kirk", 1.0)] {
        cluster.auth = Some(secured::login(user));
        let id = create(&cluster, follower, user).await;
        let range = json!({"start_time": start * 1000, "end_time": (start + 60) * 1000});
        let path = format!("{API}/{id}/_start");
        let (status, started) = cluster
            .call(follower, Method::POST, &path, Some(&range.to_string()))
            .await;
        assert_eq!(status, StatusCode::OK, "{started}");
        // Every node knows how far it is.
        for at in 0..cluster.nodes.len() {
            let is_done = |found: &Value| found["historical_analysis_task"]["state"] == "FINISHED";
            cluster
                .wait(at, &format!("{API}/{id}?task=true"), is_done)
                .await;
        }
        let search = json!({"query": {"term": {"detector_id": id}}}).to_string();
        let path = format!("{API}/results/_search");
        let mut found = Value::Null;
        for _ in 0..100 {
            (_, found) = cluster
                .call(follower, Method::POST, &path, Some(&search))
                .await;
            if found["hits"]["hits"][0].is_object() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        let counted = &found["hits"]["hits"][0]["_source"]["feature_data"][0]["data"];
        assert_eq!(*counted, count, "{found}");
    }

    // Scotty may write detectors, but not read these documents, and uhura no more than that.
    for user in ["scotty", "uhura"] {
        cluster.auth = Some(secured::login(user));
        let (status, answer) = cluster
            .call(follower, Method::POST, API, Some(&count(user)))
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
        assert!(
            answer.to_string().contains("indices:data/read/search"),
            "{answer}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_next_manager_goes_on_with_a_detector() {
    let mut cluster = Cluster::start().await;
    let coordinator = cluster.node("c1");
    let now = seconds_now();
    beats(&cluster, coordinator, (now - 100, now + 200)).await;
    let id = create(&cluster, coordinator, "counts").await;
    let start = format!("{API}/{id}/_start");
    let (status, started) = cluster.call(coordinator, Method::POST, &start, None).await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let results = "/.opendistro-anomaly-results*/_search?expand_wildcards=all&size=1000&sort=data_end_time:asc";
    let ends = |found: &Value| -> Vec<i64> {
        let hits = found["hits"]["hits"].as_array().into_iter().flatten();
        hits.filter_map(|hit| hit["sort"][0].as_i64())
            .map(|end| end / 1000)
            .collect()
    };
    let green = |health: &Value| health["status"] == "green";
    let found = cluster
        .wait(coordinator, results, |found| ends(found).len() > 2)
        .await;
    let before = ends(&found).len();
    cluster.wait(coordinator, "/_cluster/health", green).await;

    let manager = cluster.node(&cluster.manager(coordinator).await);
    cluster.stop(manager).await;

    let stopped = seconds_now();
    let is_on = |found: &Value| ends(found).last().is_some_and(|end| *end > stopped + 8);
    let found = cluster.wait(coordinator, results, is_on).await;
    let ends = ends(&found);
    assert!(ends.len() > before);
    let (first, last) = (ends[0], ends[ends.len() - 1]);
    assert_eq!(ends, (first..=last).collect::<Vec<_>>());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_forecaster_is_known_and_tried_on_any_node() {
    const API: &str = "/_plugins/_forecast/forecasters";
    let cluster = Cluster::start().await;
    let follower = cluster.follower().await;
    let now = seconds_now();
    beats(&cluster, follower, (now - 100, now + 5)).await;
    let mut forecaster: Value = serde_json::from_str(&count("f")).expect("a forecaster");
    let fields = forecaster.as_object_mut().expect("fields");
    let interval = fields.remove("detection_interval").expect("an interval");
    fields.insert("forecast_interval".to_owned(), interval);
    fields.insert("horizon".to_owned(), json!(3));
    let body = forecaster.to_string();
    let (status, made) = cluster.call(follower, Method::POST, API, Some(&body)).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let id = made["_id"].as_str().expect("an id");

    let path = format!("{API}/{id}/_run_once");
    let (status, begun) = cluster.call(follower, Method::POST, &path, None).await;

    assert_eq!(status, StatusCode::OK, "{begun}");
    for at in 0..cluster.nodes.len() {
        let is_done = |found: &Value| found["run_once_task"]["state"] == "TEST_COMPLETE";
        cluster
            .wait(at, &format!("{API}/{id}?task=true"), is_done)
            .await;
    }
}
