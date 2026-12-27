use std::sync::Arc;

use axum::body::Body;
use edgewit_cluster::state::Copies;
use serde_json::json;

use super::*;

/// `logs` with two shards and a replica of each: `n1` holds the primaries, `n2` the replicas; the replica of shard 1
/// is not in sync yet.
fn cluster() -> (ClusterState, Indices, Member) {
    let mut meta = IndexMeta::new("logs").unwrap();
    meta.settings.number_of_shards = 2;
    meta.settings.number_of_replicas = 1;
    let copies = |in_sync: &[&str]| Copies {
        primary: Some("n1".to_owned()),
        replicas: vec!["n2".to_owned()],
        in_sync: in_sync.iter().map(|&node| node.to_owned()).collect(),
        ..Copies::default()
    };
    let mut state = ClusterState::default();
    let shards = vec![copies(&["n2"]), copies(&[])];
    state.allocation.insert(meta.uuid.clone(), shards);
    let member = Member {
        id: "n2".to_owned(),
        ..Member::default()
    };
    (state, Indices(Arc::new(vec![meta])), member)
}

fn answer(status: u16, body: &Value) -> Response {
    let mut response = Response::new(Body::from(body.to_string()));
    *response.status_mut() = StatusCode::from_u16(status).unwrap();
    response
}

fn counts(successful: u64) -> Value {
    json!({"_shards": {"total": 4, "successful": successful, "failed": 0}})
}

async fn merged(path: &str, other: Response) -> (StatusCode, Value) {
    let (state, indices, member) = cluster();
    let uri = path.parse().unwrap();
    let others = [(&member, other)].into_iter();
    let answer = merge(&state, &uri, indices, answer(200, &counts(2)), others).await;
    let status = answer.status();
    let bytes = to_bytes(answer.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn the_copies_of_every_node_add_up() {
    let (status, body) = merged("/_refresh", answer(200, &counts(1))).await;
    assert_eq!((status, body), (StatusCode::OK, counts(3)));
}

/// A node of an older release counts the primaries, wherever they are; a moving copy is on two nodes.
#[tokio::test]
async fn no_more_copies_succeed_than_there_are() {
    let (_, body) = merged("/_refresh", answer(200, &counts(3))).await;
    assert_eq!(body, counts(4));
}

#[tokio::test]
async fn a_node_that_does_not_answer_fails_its_active_copies() {
    let error = json!({"type": "cluster_block_exception", "reason": "node [n2] did not answer"});
    let mut down = json!({"error": error, "status": 503});
    down["error"]["root_cause"] = json!([error]);
    let shards = json!({"total": 4, "successful": 2, "failed": 1, "failures": [
        {"shard": 0, "index": "logs", "status": "SERVICE_UNAVAILABLE", "reason": error}]});
    let (status, body) = merged("/logs/_refresh", answer(503, &down)).await;
    assert_eq!(
        (status, &body["_shards"]),
        (StatusCode::SERVICE_UNAVAILABLE, &shards)
    );
    let (status, body) = merged("/logs/_flush", answer(503, &down)).await;
    assert_eq!((status, &body["_shards"]), (StatusCode::OK, &shards));
    let (status, body) = merged("/logs/_flush/synced", answer(503, &down)).await;
    let counted = json!({"_shards": {"total": 4, "successful": 2, "failed": 1}});
    assert_eq!((status, body), (StatusCode::CONFLICT, counted));
}

#[tokio::test]
async fn an_index_deleted_on_another_node_is_no_failure() {
    let gone = json!({"error": {"type": "index_not_found_exception"}, "status": 404});
    let (status, body) = merged("/logs/_refresh", answer(404, &gone)).await;
    assert_eq!((status, body), (StatusCode::OK, counts(2)));
}
