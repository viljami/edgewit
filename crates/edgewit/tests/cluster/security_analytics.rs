//! Detectors in a cluster (ADR 0423): any node takes them, the manager runs them, and each sees what its user may.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, secured};

const PATH: &str = "/_plugins/_security_analytics";

/// A rule about documents that have this field.
fn rule(field: &str) -> String {
    format!(
        "title: {field}
id: 25b9c01c-350d-4b95-bed1-836d04a4f324
description: test
status: test
author: test
date: 2026/01/02
logsource: {{product: linux}}
detection: {{one: {{{field}: '*'}}, condition: one}}
level: low
"
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn a_detector_sees_what_the_user_who_wrote_it_may_see() {
    let mut cluster = Cluster::start_as(secured::secured, Some(secured::login("admin"))).await;
    let follower = cluster.follower().await;
    secured::people(&cluster, follower).await;

    cluster.auth = Some(secured::login("kirk"));
    let mut rules = Vec::new();
    for field in ["owner", "ssn"] {
        let path = format!("{PATH}/rules?category=linux");
        let text = rule(field);
        let (status, made) = cluster
            .call(follower, Method::POST, &path, Some(&text))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        rules.push(json!({"id": made["_id"]}));
    }
    let detector = json!({
        "name": "people",
        "detector_type": "linux",
        "schedule": {"period": {"interval": 1, "unit": "SECONDS"}},
        "inputs": [{"detector_input": {"indices": ["people"], "custom_rules": rules}}],
        "triggers": [],
    })
    .to_string();
    let detectors = format!("{PATH}/detectors");
    let (status, made) = cluster
        .call(follower, Method::POST, &detectors, Some(&detector))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");

    cluster.auth = Some(secured::login("admin"));
    for (id, owner) in [("7", "spock"), ("8", "kirk")] {
        let document = json!({"owner": owner, "ssn": "ssn"}).to_string();
        let path = format!("/people/_doc/{id}?refresh=true");
        let (status, answer) = cluster
            .call(follower, Method::PUT, &path, Some(&document))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }

    // Kirk's detector sees the document of kirk, without its `ssn`. The finding is seen from every node.
    let findings = format!("{PATH}/findings/_search");
    for at in 0..cluster.nodes.len() {
        let is_found = |found: &Value| found["total_findings"] == 1;
        let found = cluster.wait(at, &findings, is_found).await;
        let finding = &found["findings"][0];
        assert_eq!(finding["related_doc_ids"], json!(["8"]));
        let queries = finding["queries"].as_array().expect("queries");
        assert_eq!(queries.len(), 1, "{queries:?}");
        assert_eq!(queries[0]["name"], "owner");
    }

    // Somebody who may write detectors but not read the index is refused.
    cluster.auth = Some(secured::login("uhura"));
    let (status, answer) = cluster
        .call(follower, Method::POST, &detectors, Some(&detector))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(
        answer.to_string().contains("indices:data/read/search"),
        "{answer}"
    );
}

/// Kirk may see neither the documents of others nor any `ssn`, and so his rules put nothing together by them.
#[tokio::test(flavor = "multi_thread")]
async fn a_correlation_rule_sees_what_the_user_who_wrote_it_may_see() {
    let mut cluster = Cluster::start_as(secured::secured, Some(secured::login("admin"))).await;
    let follower = cluster.follower().await;
    secured::people(&cluster, follower).await;
    let path = format!("{PATH}/rules?category=linux");
    let text = rule("owner");
    let (status, made) = cluster
        .call(follower, Method::POST, &path, Some(&text))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let detector = json!({
        "name": "people",
        "detector_type": "linux",
        "schedule": {"period": {"interval": 1, "unit": "SECONDS"}},
        "inputs": [{"detector_input": {"indices": ["people"], "custom_rules": [{"id": made["_id"]}]}}],
        "triggers": [],
    });
    let path = format!("{PATH}/detectors");
    let (status, made) = cluster
        .call(follower, Method::POST, &path, Some(&detector.to_string()))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");

    let correlation = |field: &str| {
        let query = json!({"index": "people", "category": "linux", "field": field});
        json!({"name": "same value", "correlate": [query]}).to_string()
    };
    let rules = format!("{PATH}/correlation/rules");
    cluster.auth = Some(secured::login("kirk"));
    for field in ["owner", "ssn"] {
        let path = format!("{rules}/{field}");
        let (status, made) = cluster
            .call(follower, Method::PUT, &path, Some(&correlation(field)))
            .await;
        assert_eq!(status, StatusCode::OK, "{made}");
    }
    cluster.auth = Some(secured::login("uhura"));
    let (status, answer) = cluster
        .call(follower, Method::POST, &rules, Some(&correlation("owner")))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(
        answer.to_string().contains("indices:data/read/search"),
        "{answer}"
    );

    cluster.auth = Some(secured::login("admin"));
    for (id, owner) in [
        ("11", "spock"),
        ("12", "spock"),
        ("13", "kirk"),
        ("14", "kirk"),
    ] {
        let document = json!({"owner": owner, "ssn": "ssn"}).to_string();
        let path = format!("/people/_doc/{id}?refresh=true");
        let (status, answer) = cluster
            .call(follower, Method::PUT, &path, Some(&document))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    let correlations = format!("{PATH}/correlations?start_timestamp=0");
    for at in 0..cluster.nodes.len() {
        let is_found = |found: &Value| found["findings"][0].is_object();
        let found = cluster.wait(at, &correlations, is_found).await;
        let pairs = found["findings"].as_array().expect("a list");
        assert_eq!(pairs.len(), 1, "{found}");
        assert_eq!(pairs[0]["rules"], json!(["owner"]));
    }
}
