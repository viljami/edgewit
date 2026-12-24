//! Taking a zone out of service (ADR 0212): its nodes, the cluster manager among them, hand over what they hold and
//! are no longer members that count, until the zone is brought back. Each node is in a `place` of its own name.

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, REPLICATED};

const WEIGHTS: &str = "/_cluster/routing/awareness/place/weights";
const OUT: &str = "/_cluster/decommission/awareness";
const STATUS: &str = "/_cluster/decommission/awareness/place/_status";

/// A cluster with each node in a place of its own name, `logs` with a replica of each shard, and the node to ask.
async fn places() -> (Cluster, usize) {
    let place = ("node.attr.place".to_owned(), "{name}".to_owned());
    let cluster = Cluster::start_with(|_| vec![place]).await;
    let at = cluster.logs(REPLICATED).await;
    let settings = json!({"persistent": {
        "cluster.routing.allocation.awareness.attributes": "place",
        "cluster.routing.allocation.awareness.force.place.values": "n1,n2,n3",
    }});
    ask(&cluster, at, Method::PUT, "/_cluster/settings", settings).await;
    (cluster, at)
}

async fn ask(cluster: &Cluster, at: usize, method: Method, path: &str, body: Value) -> Value {
    let body = body.to_string();
    let (status, answer) = cluster.call(at, method, path, Some(&body)).await;
    assert_eq!(status, StatusCode::OK, "{path}: {answer}");
    answer
}

/// The reason of a refusal with 400 `decommissioning_failed_exception`.
async fn refused(cluster: &Cluster, at: usize, place: &str) -> String {
    let path = format!("{OUT}/place/{place}");
    let (status, answer) = cluster.call(at, Method::PUT, &path, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    let error = &answer["error"];
    assert_eq!(error["type"], "decommissioning_failed_exception");
    let named =
        format!("[DecommissionAttribute{{attributeName='place', attributeValue='{place}'}}] ");
    let reason = error["reason"]
        .as_str()
        .and_then(|text| text.strip_prefix(&named));
    reason.expect("the place in the reason").to_owned()
}

/// Weights that leave the searches to the places other than `out`, for version `version`.
fn without(out: &str, version: i64) -> Value {
    let weight = |name: &str| if name == out { "0" } else { "1" };
    let weights = json!({"n1": weight("n1"), "n2": weight("n2"), "n3": weight("n3")});
    json!({"weights": weights, "_version": version})
}

#[tokio::test(flavor = "multi_thread")]
async fn the_managers_place_goes_out_of_service_and_comes_back() {
    let (cluster, at) = places().await;
    let going = cluster.manager(at).await;
    let staying = if going == "n1" { "n2" } else { "n1" };
    assert_eq!(
        refused(&cluster, at, &going).await,
        "no weights are specified to attribute [place]"
    );
    ask(&cluster, at, Method::PUT, WEIGHTS, without(&going, -1)).await;
    assert_eq!(
        refused(&cluster, at, staying).await,
        "weight for decommissioned attribute is expected to be [0.0] but found [1.0]"
    );

    let path = format!("{OUT}/place/{going}?delay_timeout=2s");
    ask(&cluster, at, Method::PUT, &path, json!({})).await;
    let draining = json!({ &going: "DRAINING" });
    cluster.wait(at, STATUS, |status| *status == draining).await;
    // It still counts, and it is no longer the manager.
    cluster.wait_for_nodes(at, 4).await;
    assert_ne!(cluster.manager(at).await, going);
    assert_eq!(
        refused(&cluster, at, &going).await,
        "same request is already in status [DRAINING]"
    );
    assert!(refused(&cluster, at, staying).await.contains("inflight"));
    let (status, answer) = cluster
        .call(at, Method::PUT, WEIGHTS, Some(&without("", 0).to_string()))
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");

    let out = json!({ &going: "SUCCESSFUL" });
    cluster.wait(at, STATUS, |status| *status == out).await;
    cluster.wait_for_nodes(at, 3).await;
    let already = refused(&cluster, at, staying).await;
    assert!(already.contains("already successfully decommissioned"));
    let state = cluster.get(at, "/_cluster/state/metadata").await;
    let shown = &state["metadata"]["decommissionedAttribute"];
    assert_eq!(shown["awareness"], json!({ "place": &going }), "{shown}");
    assert_eq!(shown["status"], "successful", "{shown}");

    // The others serve everything, and the node that is out passes on what it is asked.
    let health = cluster.get(at, "/_cluster/health").await;
    assert_eq!(health["active_primary_shards"], 3, "{health}");
    let node = cluster.node(&going);
    for (id, at) in [("a", at), ("b", node)] {
        let path = format!("/logs/_doc/{id}?refresh=true");
        let (status, written) = cluster
            .call(at, Method::PUT, &path, Some(r#"{"n":1}"#))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{written}");
    }
    assert_eq!(cluster.get(at, "/logs/_count").await["count"], 12);
    assert_eq!(cluster.get(node, "/logs/_count").await["count"], 12);

    ask(&cluster, at, Method::DELETE, OUT, json!({})).await;
    cluster.wait_for_nodes(at, 4).await;
    let green = |health: &Value| health["status"] == "green" && health["active_shards"] == 6;
    cluster.wait(at, "/_cluster/health", green).await;
    cluster
        .wait(at, STATUS, |status| *status == json!({}))
        .await;
    assert_eq!(cluster.get(at, "/logs/_count").await["count"], 12);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_node_of_a_place_that_is_out_cannot_join_until_it_is_back() {
    let (mut cluster, at) = places().await;
    ask(&cluster, at, Method::PUT, WEIGHTS, without("n3", -1)).await;
    let path = format!("{OUT}/place/n3?no_delay=true");
    ask(&cluster, at, Method::PUT, &path, json!({})).await;
    cluster.wait_for_nodes(at, 3).await;

    let node = cluster.node("n3");
    cluster.stop(node).await;
    cluster.restart(node);
    let out = |status: &Value| *status == json!({"n3": "SUCCESSFUL"});
    cluster.wait(node, STATUS, out).await;
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    cluster.wait_for_nodes(at, 3).await;

    ask(&cluster, at, Method::DELETE, OUT, json!({})).await;
    cluster.wait_for_nodes(at, 4).await;
    let green = |health: &Value| health["status"] == "green";
    cluster.wait(at, "/_cluster/health", green).await;
    // It votes again: with it and `n2`, two of three votes still elect a manager.
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    let other = cluster.node("n1");
    cluster.stop(other).await;
    cluster.wait_for_nodes(at, 3).await;
}

/// Without most of the votes that are left nothing could change any more, not even to bring the place back.
#[tokio::test(flavor = "multi_thread")]
async fn no_voters_go_while_too_few_of_the_others_are_here() {
    let (mut cluster, at) = places().await;
    let manager = cluster.manager(at).await;
    let away = cluster.follower().await;
    let away_name = cluster.nodes[away].name.clone();
    ask(&cluster, at, Method::PUT, WEIGHTS, without(&manager, -1)).await;
    cluster.stop(away).await;
    cluster.wait_for_nodes(at, 3).await;

    let too_few =
        "most of the cluster-manager-eligible nodes that would be left to vote have to be here";
    assert_eq!(refused(&cluster, at, &manager).await, too_few);
    let exclude = format!("/_cluster/voting_config_exclusions?node_names={manager}");
    let (status, answer) = cluster.call(at, Method::POST, &exclude, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(answer["error"]["reason"], too_few, "{answer}");

    // The one that is away can go, and then so can one of the two that are here.
    for name in [&away_name, &manager] {
        let exclude = format!("/_cluster/voting_config_exclusions?node_names={name}");
        let (status, answer) = cluster.call(at, Method::POST, &exclude, None).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }
    let settings = json!({"persistent": {"action.auto_create_index": "false"}});
    ask(&cluster, at, Method::PUT, "/_cluster/settings", settings).await;
}
