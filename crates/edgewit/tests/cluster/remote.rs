//! Remote clusters (ADR 0085): `cluster.remote.<alias>.seeds` names a cluster by its nodes' transport addresses, and
//! `GET /_remote/info` says whether it answers. A cluster may name itself; an address nothing listens on is not
//! connected.

use http::{Method, StatusCode};
use serde_json::json;

use super::{Cluster, free_ports};

#[tokio::test(flavor = "multi_thread")]
async fn remote_info_reports_which_remote_clusters_answer() {
    let cluster = Cluster::start().await;
    let at = cluster.node("c1");
    let seed = format!("127.0.0.1:{}", cluster.nodes[0].transport);
    let nowhere = format!("127.0.0.1:{}", free_ports(1)[0]);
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
