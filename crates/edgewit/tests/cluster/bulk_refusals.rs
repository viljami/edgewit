//! A `_bulk` that is refused as a whole writes nothing on any node, and its error is the single node's.

use std::fmt::Write as _;

use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::Cluster;

const INDEX: &str = r#"{"settings":{"number_of_shards":3,"number_of_replicas":0}}"#;

/// `count` good operations, enough ids for every node to get some.
fn good(count: usize) -> String {
    (0..count).fold(String::new(), |mut body, n| {
        let _ = writeln!(
            body,
            "{{\"index\":{{\"_index\":\"logs\",\"_id\":\"new-{n}\"}}}}\n{{\"n\":{n}}}"
        );
        body
    })
}

/// The lines that end a bulk of good operations, and the type and the reason of the refusal.
const REFUSED: &[(&str, &str, &str)] = &[
    (
        "{\"index\":{\"_index\":\"logs\",\"_id\":\"1\",\"if_seq_no\":1}}\n{\"n\":1}\n",
        "action_request_validation_exception",
        "Validation Failed: 1: ifSeqNo is set, but primary term is [0];",
    ),
    (
        "{\"update\":{\"_index\":\"logs\"}}\n{\"doc\":{\"n\":1}}\n",
        "action_request_validation_exception",
        "Validation Failed: 1: id is missing;",
    ),
    (
        "{\"delete\":{\"_index\":\"logs\"}}\n",
        "action_request_validation_exception",
        "Validation Failed: 1: id is missing;",
    ),
    (
        "{\"index\":{\"_id\":\"1\"}}\n{\"n\":1}\n",
        "action_request_validation_exception",
        "Validation Failed: 1: index is missing;",
    ),
    (
        "{\"index\":{\"_index\":\"logs\",\"_id\":\"1\"}}\n{\"n\":1}",
        "illegal_argument_exception",
        "The bulk request must be terminated by a newline [\\n]",
    ),
];

async fn count(cluster: &Cluster, at: usize) -> Value {
    let (status, answer) = cluster.call(at, Method::POST, "/logs/_refresh", None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    cluster.get(at, "/logs/_count").await["count"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_refused_bulk_writes_nothing_on_any_node() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(INDEX).await;

    for (last, kind, reason) in REFUSED {
        // One batch of a node, and more than that.
        for operations in [30, 1500] {
            let body = good(operations) + last;
            let (status, refused) = cluster.call(at, Method::POST, "/_bulk", Some(&body)).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{last}: {refused}");
            assert_eq!(refused["error"]["type"], *kind, "{last}");
            assert_eq!(refused["error"]["reason"], *reason, "{last}");
            assert_eq!(count(&cluster, at).await, 10, "{operations} and {last}");
        }
    }

    // Nor does it create an index, whether an operation or a parameter is refused.
    let missing = "{\"index\":{\"_index\":\"missing\"}}\n{\"n\":1}\n";
    for (path, body) in [
        (
            "/_bulk",
            missing.to_owned() + "{\"delete\":{\"_index\":\"logs\"}}\n",
        ),
        ("/_bulk?refresh=bogus", missing.to_owned()),
        ("/_bulk?bogus=1", missing.to_owned()),
    ] {
        let (status, refused) = cluster.call(at, Method::POST, path, Some(&body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {refused}");
        let (status, _) = cluster.call(at, Method::GET, "/missing", None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
}

/// As on a single node: an action without its source line is dropped, and a condition on a document that has no id yet
/// has nothing to compare with in a `_bulk` and is refused for `POST /{index}/_doc`.
#[tokio::test(flavor = "multi_thread")]
async fn a_generated_id_and_a_missing_source_are_treated_as_on_a_single_node() {
    let cluster = Cluster::start().await;
    let at = cluster.logs(INDEX).await;

    let condition = json!({"index": {"_index": "logs", "if_seq_no": 5, "if_primary_term": 1}});
    let body = format!("{condition}\n{{\"n\":1}}\n{}{condition}\n", good(5));
    let (status, answer) = cluster.call(at, Method::POST, "/_bulk", Some(&body)).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["errors"], false, "{answer}");
    assert_eq!(
        answer["items"].as_array().map(Vec::len),
        Some(6),
        "{answer}"
    );

    let path = "/logs/_doc?if_seq_no=5&if_primary_term=1";
    let (status, refused) = cluster
        .call(at, Method::POST, path, Some(r#"{"n":1}"#))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert_eq!(
        refused["error"]["reason"],
        "Validation Failed: 1: create operations do not support compare and set. use index instead;"
    );
    assert_eq!(count(&cluster, at).await, 16);
}
