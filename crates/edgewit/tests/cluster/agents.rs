//! Agents in a cluster (ADR 0351): every node runs them, with the rights of the user who asks.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, secured};

/// The owners of the documents that the parts of `answer` have.
fn owners(answer: &Value) -> Vec<String> {
    let found = &answer["inference_results"][0]["output"][0]["result"];
    let Some(found) = found.as_str() else {
        panic!("a text: {answer}")
    };
    let hits = found
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("a hit"));
    hits.map(|hit| hit["_source"]["owner"].to_string())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_finds_what_its_user_may_read_on_every_node() {
    let mut cluster = Cluster::start_as(secured::secured, Some(secured::login("admin"))).await;
    let follower = cluster.follower().await;
    secured::people(&cluster, follower).await;
    let find = json!({"index": "people", "query": {"size": 100}});
    let agent = json!({"name": "finder", "agent_id": "finder", "type": "flow", "tools": [
        {"type": "SearchIndexTool", "parameters": {"input": find.to_string()}},
    ]});
    let register = "/_plugins/_ml/agents/_register";
    let agent = agent.to_string();
    let (status, answer) = cluster
        .call(follower, Method::POST, register, Some(&agent))
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let one = "/_plugins/_ml/agents/finder";
    let run = format!("{one}/_execute");
    let alone = format!("{run}?async=true");
    let given = r#"{"parameters": {}}"#;
    for at in 0..cluster.nodes.len() {
        cluster.auth = Some(secured::login("admin"));
        cluster
            .wait(at, one, |found| found["name"] == "finder")
            .await;
        let (_, all) = cluster.call(at, Method::POST, &run, Some(given)).await;
        assert!(owners(&all).iter().any(|owner| owner != "\"kirk\""));
        cluster.auth = Some(secured::login("kirk"));
        let (_, seen) = cluster.call(at, Method::POST, &run, Some(given)).await;
        let of_kirk = owners(&seen);
        assert!(!of_kirk.is_empty());
        assert!(of_kirk.iter().all(|owner| owner == "\"kirk\""));
        // The same when nobody waits for it. Only who may read tasks gets the answer.
        let (status, begun) = cluster.call(at, Method::POST, &alone, Some(given)).await;
        assert_eq!(status, StatusCode::OK, "{begun}");
        let id = begun["task_id"].as_str().expect("an id");
        let task = format!("/_plugins/_ml/tasks/{id}");
        let (status, _) = cluster.call(at, Method::GET, &task, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        cluster.auth = Some(secured::login("admin"));
        let is_over = |task: &Value| task["state"] == "COMPLETED";
        let task = cluster.wait(at, &task, is_over).await;
        assert_eq!(owners(&task["response"]), of_kirk);
    }
}

/// The cluster's state changes while agents begin. None of their tasks is lost to a state that did not have it yet.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_outlives_the_changes_around_it() {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    cluster.call(at, Method::PUT, "/notes", Some("{}")).await;
    let find = json!({"index": "notes", "query": {"size": 1}}).to_string();
    let agent = json!({"name": "finder", "agent_id": "finder", "type": "flow", "tools": [
        {"type": "SearchIndexTool", "parameters": {"input": find}},
    ]});
    let register = "/_plugins/_ml/agents/_register";
    let agent = agent.to_string();
    let (status, answer) = cluster.call(at, Method::POST, register, Some(&agent)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");

    let run = "/_plugins/_ml/agents/finder/_execute?async=true";
    let begin = async || {
        let given = r#"{"parameters": {}}"#;
        let (status, begun) = cluster.call(at, Method::POST, run, Some(given)).await;
        assert_eq!(status, StatusCode::OK, "{begun}");
        begun["task_id"].as_str().expect("an id").to_owned()
    };
    let change = async |n: usize| {
        let alias = format!("/notes/_alias/a{n}");
        cluster.call(at, Method::PUT, &alias, None).await;
    };
    let runs = futures_util::future::join_all((0..24).map(|_| begin()));
    let changes = futures_util::future::join_all((0..24).map(change));
    let (tasks, _) = tokio::join!(runs, changes);
    for task in tasks {
        let path = format!("/_plugins/_ml/tasks/{task}");
        cluster
            .wait(at, &path, |task| task["state"] == "COMPLETED")
            .await;
    }
}
