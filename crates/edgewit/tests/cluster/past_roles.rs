//! Settings that reach past the roles in a cluster (ADR 0514): every node has the two that are cluster settings, and
//! an immutable index stays as it is whichever node is asked.

use std::path::Path;

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{
    Cluster,
    secured::{ids, login, people, secured},
};

fn with_immutable(dir: &Path) -> Vec<(String, String)> {
    let mut env = secured(dir);
    let name = "plugins.security.compliance.immutable_indices";
    env.push((name.to_owned(), "ledger".to_owned()));
    env
}

async fn status(cluster: &Cluster, at: usize, method: Method, path: &str, body: &Value) -> u16 {
    let (status, _) = cluster
        .call(at, method, path, Some(&body.to_string()))
        .await;
    status.as_u16()
}

#[tokio::test(flavor = "multi_thread")]
async fn every_node_knows_how_far_the_roles_reach() {
    let mut cluster = Cluster::start_as(secured, Some(login("admin"))).await;
    let coordinator = cluster.node("c1");
    people(&cluster, coordinator).await;
    let settings = json!({"persistent": {
        "plugins.security.dls.write_blocked": true,
        "plugins.security.dfm_empty_overrides_all": true,
    }});
    let set = status(
        &cluster,
        coordinator,
        Method::PUT,
        "/_cluster/settings",
        &settings,
    )
    .await;
    assert_eq!(set, 200);

    for at in 0..cluster.nodes.len() {
        // Another role of sulu's hides nothing of the index.
        cluster.auth = Some(login("sulu"));
        cluster
            .wait(at, "/people/_search", |found| {
                ids(&found["hits"]["hits"]).len() == 6
            })
            .await;
        cluster.auth = Some(login("scotty"));
        let written = status(&cluster, at, Method::PUT, "/people/_doc/1", &json!({})).await;
        let elsewhere = status(&cluster, at, Method::PUT, "/copies-1/_doc/1", &json!({})).await;
        assert_eq!((written, elsewhere / 100), (403, 2), "node {at}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_immutable_index_only_grows_on_every_node() {
    let cluster = Cluster::start_as(with_immutable, Some(login("admin"))).await;
    let coordinator = cluster.node("c1");
    let none = json!({});
    let made = status(
        &cluster,
        coordinator,
        Method::PUT,
        "/ledger/_doc/1",
        &json!({"a": 1}),
    )
    .await;
    assert_eq!(made, 201);

    for at in 0..cluster.nodes.len() {
        let bulk = "{\"delete\":{\"_index\":\"ledger\",\"_id\":\"1\"}}\n{\"index\":{\"_index\":\"ledger\",\"_id\":\"1\"}}\n{}\n";
        let (_, answer) = cluster.call(at, Method::POST, "/_bulk", Some(bulk)).await;
        let add = json!({"actions": [{"add": {"index": "ledger", "alias": "x"}}]});
        let all = json!({"query": {"match_all": {}}});

        assert_eq!(answer["items"][0]["delete"]["status"], 403, "{answer}");
        assert_eq!(answer["items"][1]["create"]["status"], 409, "{answer}");
        for (method, path, body, expected) in [
            (Method::PUT, "/ledger/_doc/1", &none, 409),
            (Method::DELETE, "/ledger/_doc/1", &none, 403),
            (
                Method::POST,
                "/ledger/_update/1",
                &json!({"doc": {"a": 2}}),
                403,
            ),
            (Method::POST, "/ledger/_delete_by_query", &all, 403),
            (Method::POST, "/_aliases", &add, 403),
            (Method::POST, "/ledger/_close", &none, 403),
            (Method::DELETE, "/ledger", &none, 403),
        ] {
            let answered = status(&cluster, at, method, path, body).await;
            assert_eq!(answered, expected, "node {at}: {path}");
        }
        let (found, document) = cluster.call(at, Method::GET, "/ledger/_doc/1", None).await;
        assert_eq!(
            (found, &document["_source"]["a"]),
            (StatusCode::OK, &json!(1))
        );
    }
}
