//! Remote clusters (ADR 0085): `cluster.remote.<alias>.seeds` names a cluster by its nodes' transport addresses, and
//! `GET /_remote/info` says whether it answers. A cluster may name itself; an address nothing listens on is not
//! connected.

use edgewit_testkit_ports::free_port;
use http::{Method, StatusCode};
use serde_json::json;

use super::{Cluster, LOGS, SEARCH};

#[tokio::test(flavor = "multi_thread")]
async fn remote_info_reports_which_remote_clusters_answer() {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    let seed = format!("127.0.0.1:{}", cluster.nodes[0].transport);
    let nowhere = format!("127.0.0.1:{}", free_port());
    let settings = json!({"persistent": {
        "cluster.remote.self.seeds": [seed],
        "cluster.remote.gone.seeds": [nowhere],
        "cluster.remote.gone.skip_unavailable": true,
    }})
    .to_string();
    let (status, body) = cluster
        .call(at, Method::PUT, "/_cluster/settings", Some(&settings))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let info = cluster.get(at, "/_remote/info").await;
    assert_eq!(
        info,
        json!({
            "gone": {
                "connected": false, "mode": "sniff", "seeds": [nowhere], "num_nodes_connected": 0,
                "max_connections_per_cluster": 3, "initial_connect_timeout": "30s", "skip_unavailable": true,
            },
            "self": {
                "connected": true, "mode": "sniff", "seeds": [seed], "num_nodes_connected": 1,
                "max_connections_per_cluster": 3, "initial_connect_timeout": "30s", "skip_unavailable": false,
            },
        })
    );
    let settings = cluster
        .get(at, "/_cluster/settings?flat_settings=true")
        .await;
    assert_eq!(
        settings["persistent"]["cluster.remote.self.seeds"],
        json!([seed])
    );
}

/// A search of `logs,self:logs,gone:logs`: the cluster's own `logs` and, through the remote `self`, the same index
/// again, reduced together; the remote hits are named `self:logs`, and `gone`, which may be skipped, is.
#[tokio::test(flavor = "multi_thread")]
async fn search_reaches_remote_clusters_and_skips_unavailable_ones() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;
    let seed = format!("127.0.0.1:{}", cluster.nodes[0].transport);
    let nowhere = format!("127.0.0.1:{}", free_port());
    let settings = json!({"persistent": {
        "cluster.remote.self.seeds": [seed],
        "cluster.remote.gone.seeds": [nowhere],
        "cluster.remote.gone.skip_unavailable": true,
        "cluster.remote.down.seeds": [nowhere],
    }})
    .to_string();
    let (status, body) = cluster
        .call(at, Method::PUT, "/_cluster/settings", Some(&settings))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, found) = cluster
        .call(
            at,
            Method::POST,
            "/logs,self:logs,gone:logs/_search",
            Some(SEARCH),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(
        found["_clusters"],
        json!({"total": 3, "successful": 2, "skipped": 1})
    );
    assert_eq!(found["hits"]["total"]["value"], 20, "{found}");
    assert_eq!(found["_shards"]["total"], 6, "{found}");
    assert_eq!(found["aggregations"]["sum"]["value"], 90.0, "{found}");
    let mut top: Vec<(String, i64)> = found["hits"]["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .map(|hit| {
            (
                hit["_index"].as_str().expect("_index").to_owned(),
                hit["_source"]["n"].as_i64().expect("n"),
            )
        })
        .collect();
    top.truncate(2);
    top.sort();
    assert_eq!(
        top,
        [("logs".to_owned(), 9), ("self:logs".to_owned(), 9)],
        "{found}"
    );

    let high = json!({"range": {"n": {"gte": 7}}});
    let body = json!({"size": 0, "aggs": {
        "high": {"filter": high}, "split": {"filters": {"filters": [high], "other_bucket": true}},
    }})
    .to_string();
    let (status, found) = cluster
        .call(at, Method::POST, "/logs,self:logs/_search", Some(&body))
        .await;
    assert_eq!(status, StatusCode::OK, "{found}");
    let aggs = json!({"high": {"doc_count": 6}, "split": {"buckets": [{"doc_count": 6}, {"doc_count": 14}]}});
    assert_eq!(found["aggregations"], aggs);

    let (status, failed) = cluster
        .call(
            at,
            Method::POST,
            "/self:logs,down:logs/_search",
            Some(SEARCH),
        )
        .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{failed}");
    assert_eq!(
        failed["error"]["type"], "connect_transport_exception",
        "{failed}"
    );
}

/// `_count` and `_msearch` reach remote clusters as `_search` does: `logs,self:logs` counts the cluster's own `logs`
/// and, through the remote `self`, the same index again.
#[tokio::test(flavor = "multi_thread")]
async fn count_and_msearch_reach_remote_clusters() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(LOGS).await;
    let seed = format!("127.0.0.1:{}", cluster.nodes[0].transport);
    let settings = json!({"persistent": {"cluster.remote.self.seeds": [seed]}}).to_string();
    let (status, body) = cluster
        .call(at, Method::PUT, "/_cluster/settings", Some(&settings))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let counted = cluster.get(at, "/logs,self:logs/_count").await;
    assert_eq!(
        counted,
        json!({"count": 20, "_shards": {"total": 6, "successful": 6, "skipped": 0, "failed": 0}})
    );
    let (status, filtered) = cluster
        .call(
            at,
            Method::POST,
            "/self:logs/_count",
            Some(r#"{"query":{"term":{"tag":"t0"}}}"#),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{filtered}");
    assert_eq!(filtered["count"], 4, "{filtered}");
    let (status, missing) = cluster
        .call(at, Method::GET, "/self:nope/_count", None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
    assert_eq!(
        missing["error"]["type"], "index_not_found_exception",
        "{missing}"
    );

    let lines = concat!(
        "{\"index\":\"self:logs\"}\n{\"size\":0}\n",
        "{\"index\":\"logs,self:logs\"}\n{\"query\":{\"term\":{\"n\":9}}}\n",
    );
    let (status, found) = cluster
        .call(at, Method::POST, "/_msearch", Some(lines))
        .await;
    assert_eq!(status, StatusCode::OK, "{found}");
    let responses = found["responses"].as_array().expect("responses");
    assert_eq!(responses[0]["hits"]["total"]["value"], 10, "{found}");
    assert_eq!(
        responses[0]["_clusters"],
        json!({"total": 1, "successful": 1, "skipped": 0})
    );
    assert_eq!(responses[1]["status"], 200, "{found}");
    let mut indices: Vec<&str> = responses[1]["hits"]["hits"]
        .as_array()
        .expect("hits")
        .iter()
        .filter_map(|hit| hit["_index"].as_str())
        .collect();
    indices.sort_unstable();
    assert_eq!(indices, ["logs", "self:logs"], "{found}");
    assert_eq!(
        responses[1]["_clusters"],
        json!({"total": 2, "successful": 2, "skipped": 0})
    );
}
