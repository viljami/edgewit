//! Hidden indices in a cluster (ADR 0110): the coordinating node `c1`, which holds no shards, and the nodes it asks
//! agree on which indices a wildcard reaches.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, LOGS};

#[tokio::test(flavor = "multi_thread")]
async fn every_node_expands_a_wildcard_alike() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;
    let hidden = json!({"settings": {"index.hidden": true, "index.number_of_replicas": 0}});
    for (method, path, body, status) in [
        (Method::PUT, "/log-hid", hidden.to_string(), StatusCode::OK),
        (
            Method::PUT,
            "/log-hid/_doc/1?refresh=true",
            r#"{"n":1}"#.to_owned(),
            StatusCode::CREATED,
        ),
    ] {
        let (got, answer) = cluster.call(at, method, path, Some(&body)).await;
        assert_eq!(got, status, "{answer}");
    }
    let get = async |path: &str| -> Value {
        let (status, answer) = cluster.call(at, Method::GET, path, None).await;
        assert_eq!(status, StatusCode::OK, "{path} -> {answer}");
        answer
    };

    // `logs` holds ten documents, the hidden index one.
    assert_eq!(get("/log*/_count").await["count"], 10);
    assert_eq!(get("/log*/_count?expand_wildcards=all").await["count"], 11);
    let stats = get("/log*/_stats/docs?expand_wildcards=all").await;
    assert_eq!(stats["_all"]["primaries"]["docs"]["count"], 11, "{stats}");
    let searches = concat!(
        "{\"index\":\"log*\"}\n{}\n",
        "{\"index\":\"log*\",\"expand_wildcards\":\"all\"}\n{}\n",
    );
    let (_, answer) = cluster
        .call(at, Method::POST, "/_msearch", Some(searches))
        .await;
    let totals: Vec<&Value> = (0..2)
        .map(|at| &answer["responses"][at]["hits"]["total"]["value"])
        .collect();
    assert_eq!(totals, [&json!(10), &json!(11)], "{answer}");
}
