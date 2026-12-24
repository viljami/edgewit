//! `collapse` over shards on several nodes: each shard gives the best hit of each value, and the node that was asked
//! keeps the best of all.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, LOGS};

/// A collapsed search over shards on three nodes keeps the best hit of each value over all of them, and fills each
/// group's `inner_hits` with a search of the group (ADR 0092).
#[tokio::test(flavor = "multi_thread")]
async fn collapse_keeps_the_best_hit_of_each_value_over_every_node() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;
    let body = r#"{"sort":[{"n":"desc"}],"collapse":{"field":"tag",
        "inner_hits":{"name":"top","size":2,"sort":[{"n":"desc"}]}}}"#;
    let (status, found) = cluster
        .call(at, Method::POST, "/logs/_search", Some(body))
        .await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["hits"]["total"]["value"], 10, "{found}");
    let heads: Vec<(&Value, &Value)> = found["hits"]["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .map(|hit| (&hit["_id"], &hit["fields"]["tag"][0]))
        .collect();
    assert_eq!(
        heads,
        [
            (&json!("9"), &json!("t0")),
            (&json!("8"), &json!("t2")),
            (&json!("7"), &json!("t1"))
        ]
    );
    let top = &found["hits"]["hits"][0]["inner_hits"]["top"]["hits"];
    assert_eq!(top["total"]["value"], 4, "{found}");
    let inner: Vec<&Value> = top["hits"]
        .as_array()
        .expect("inner hits")
        .iter()
        .map(|hit| &hit["_id"])
        .collect();
    assert_eq!(inner, [&json!("9"), &json!("6")]);
}

/// The documents without a value, on any node, are one group, with its own hits inside (ADR 0242).
#[tokio::test(flavor = "multi_thread")]
async fn documents_without_a_value_are_one_group_over_every_node() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;
    for n in 20..26 {
        let path = format!("/logs/_doc/{n}?refresh=true");
        let source = json!({ "n": n }).to_string();
        let (status, answer) = cluster.call(at, Method::PUT, &path, Some(&source)).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    let inner = json!({"name": "top", "size": 1, "sort": [{"n": "asc"}], "docvalue_fields": ["n"]});
    let body = json!({"sort": [{"n": "desc"}], "size": 2, "collapse": {"field": "tag", "inner_hits": inner}});
    let (status, found) = cluster
        .call(at, Method::POST, "/logs/_search", Some(&body.to_string()))
        .await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["hits"]["total"]["value"], 16, "{found}");
    let shown = |hit: &Value| {
        let inner = &hit["inner_hits"]["top"]["hits"];
        let first = &inner["hits"][0];
        json!([
            hit["_id"],
            hit["fields"],
            inner["total"]["value"],
            first["_id"],
            first["fields"]["n"]
        ])
    };
    let hits = found["hits"]["hits"].as_array().expect("hits");
    let hits: Vec<Value> = hits.iter().map(shown).collect();
    let expected = [
        json!(["25", null, 6, "20", [20]]),
        json!(["9", {"tag": ["t0"]}, 4, "0", [0]]),
    ];
    assert_eq!(hits, expected, "{found}");
}
