//! Experiments and kept searches in a cluster (ADR 0348): any node takes them, and an experiment reads what its user may.

use std::time::{Duration, Instant};

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, secured};

const API: &str = "/_plugins/_search_relevance";

/// Writes `body` at `path`: the id in the answer.
async fn put(cluster: &Cluster, at: usize, path: &str, body: &Value) -> String {
    let path = format!("{API}/{path}");
    let (status, made) = cluster
        .call(at, Method::PUT, &path, Some(&body.to_string()))
        .await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let id = made.as_object().and_then(|made| {
        let mut ids = made.iter().filter(|(name, _)| name.ends_with("_id"));
        ids.next()?.1.as_str().map(str::to_owned)
    });
    id.expect("an id")
}

#[tokio::test(flavor = "multi_thread")]
async fn an_experiment_searches_as_the_user_who_wrote_it() {
    let mut cluster = Cluster::start_as(secured::secured, Some(secured::login("admin"))).await;
    let follower = cluster.follower().await;
    secured::people(&cluster, follower).await;
    // The admin finds all people and kirk the own ones. Scotty may write experiments, but not search for people of others.
    for (user, found) in [
        ("admin", &["1", "2", "3", "4", "5", "6"][..]),
        ("kirk", &["1", "3", "5"]),
        ("uhura", &[]),
    ] {
        cluster.auth = Some(secured::login(user));
        let set = json!({"name": "all", "querySetQueries": [{"queryText": "x"}]});
        let set = put(&cluster, follower, "query_sets", &set).await;
        let all =
            json!({"name": "all", "index": "people", "query": r#"{"query": {"match_all": {}}}"#});
        let one = put(&cluster, follower, "search_configurations", &all).await;
        let other = put(&cluster, follower, "search_configurations", &all).await;
        let experiment = json!({
            "querySetId": set, "searchConfigurationList": [one, other], "size": 10, "type": "PAIRWISE_COMPARISON",
        });
        let id = put(&cluster, follower, "experiments", &experiment).await;
        // Every node knows what came of it.
        for at in 0..cluster.nodes.len() {
            let path = format!("{API}/experiments/{id}");
            let status = |answer: &Value| answer["hits"]["hits"][0]["_source"]["status"].clone();
            let answer = cluster
                .wait(at, &path, |answer| {
                    status(answer) != "PROCESSING" && !status(answer).is_null()
                })
                .await;
            let result = &answer["hits"]["hits"][0]["_source"]["results"][0];
            if found.is_empty() {
                assert_eq!(status(&answer), "ERROR");
                let why = result["error"].as_str().unwrap_or_default();
                assert!(why.contains("indices:data/read/search"), "{answer}");
                continue;
            }
            let mut ids: Vec<&str> = result["snapshots"][0]["docIds"]
                .as_array()
                .expect("ids")
                .iter()
                .filter_map(Value::as_str)
                .collect();
            ids.sort_unstable();
            assert_eq!(ids, found, "{answer}");
        }
    }
}

/// Waits for the start of the next minute, the smallest unit of cron.
#[tokio::test(flavor = "multi_thread")]
async fn a_schedule_runs_an_experiment_as_the_user_who_wrote_it() {
    let mut cluster = Cluster::start_as(secured::secured, Some(secured::login("admin"))).await;
    let follower = cluster.follower().await;
    secured::people(&cluster, follower).await;
    let set = json!({"name": "all", "querySetQueries": [{"queryText": "x"}]});
    let set = put(&cluster, follower, "query_sets", &set).await;
    let all = json!({"name": "all", "index": "people", "query": r#"{"query": {"match_all": {}}}"#});
    let one = put(&cluster, follower, "search_configurations", &all).await;
    let other = put(&cluster, follower, "search_configurations", &all).await;
    let experiment = json!({
        "querySetId": set, "searchConfigurationList": [one, other], "size": 10, "type": "PAIRWISE_COMPARISON",
    });
    let id = put(&cluster, follower, "experiments", &experiment).await;
    // Kirk may only find the own ones of the people that the admin's experiment finds.
    cluster.auth = Some(secured::login("kirk"));
    let schedule = json!({"experimentId": id, "cronExpression": "* * * * *"}).to_string();
    let path = format!("{API}/experiments/schedule");
    let (status, answer) = cluster
        .call(follower, Method::POST, &path, Some(&schedule))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    cluster.auth = Some(secured::login("admin"));
    let path = "/.search-relevance-scheduled-experiment-history/_search?q=status:COMPLETED";
    let end = Instant::now() + Duration::from_secs(90);
    let run = loop {
        let (_, found) = cluster.call(follower, Method::GET, path, None).await;
        let run = &found["hits"]["hits"][0]["_source"];
        if run.is_object() {
            break run.clone();
        }
        assert!(Instant::now() < end, "{found}");
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    assert_eq!(run["experimentId"], id);
    let ids = run["results"][0]["snapshots"][0]["docIds"].as_array();
    let mut ids: Vec<&str> = ids.expect("ids").iter().filter_map(Value::as_str).collect();
    ids.sort_unstable();
    assert_eq!(ids, ["1", "3", "5"], "{run}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_user_cannot_look_into_other_indices_through_the_plugin() {
    let mut cluster = Cluster::start_as(secured::secured, Some(secured::login("admin"))).await;
    let follower = cluster.follower().await;
    cluster.auth = Some(secured::login("uhura"));
    let lookup =
        json!({"query": {"terms": {"name": {"index": "people", "id": "1", "path": "ssn"}}}});
    let lookup = lookup.to_string();
    for path in ["query_sets", "experiments"] {
        let path = format!("{API}/{path}/_search");
        let (status, answer) = cluster
            .call(follower, Method::POST, &path, Some(&lookup))
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
        let (status, answer) = cluster.call(follower, Method::POST, &path, None).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }
    let path = format!("{API}/query_sets");
    let sample = json!({"name": "a", "ubiQueriesIndex": "ubi_queries"}).to_string();
    let (status, answer) = cluster
        .call(follower, Method::POST, &path, Some(&sample))
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
}

#[tokio::test(flavor = "multi_thread")]
async fn any_node_keeps_a_search() {
    let cluster = Cluster::start().await;
    let follower = cluster.follower().await;
    let write = "/shop/_doc/1?refresh=true";
    let (status, _) = cluster
        .call(follower, Method::PUT, write, Some(r#"{"name": "hat"}"#))
        .await;
    assert_eq!(status, StatusCode::CREATED);
    for at in 0..cluster.nodes.len() {
        let id = format!("from-{at}");
        let search = json!({"query": {"match": {"name": "hat"}}, "ext": {"ubi": {"query_id": id}}});
        let (status, answer) = cluster
            .call(at, Method::POST, "/shop/_search", Some(&search.to_string()))
            .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(answer["ext"]["ubi"]["query_id"], id);
        let path = format!("/ubi_queries/_search?q=query_id:%22{id}%22");
        let found = cluster
            .wait(at, &path, |found| found["hits"]["total"]["value"] == 1)
            .await;
        let document = &found["hits"]["hits"][0]["_source"];
        assert_eq!(document["query_response_hit_ids"], json!(["1"]));
        let query: Value =
            serde_json::from_str(document["query"].as_str().expect("a query")).expect("the search");
        assert_eq!(query, search);
    }
}
