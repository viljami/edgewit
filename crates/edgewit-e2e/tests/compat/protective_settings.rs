//! The cluster settings that protect a cluster from its clients, as far as they can be tried on a server other tests
//! use at the same time: a block would stop those tests, so `edgewit/tests/guards.rs` covers the blocks.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/cluster-settings/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{ok, refused},
    cluster_settings,
    index::{delete_index_quietly, put_index, unique_name},
};

/// The index does not fit under the default of `cluster.max_shards_per_node` for one node.
#[tokio::test]
async fn an_index_past_a_thousand_shards_on_one_node_is_refused() {
    let name = unique_name("too-wide");
    let body = json!({"settings": {"number_of_shards": 1001, "number_of_replicas": 0}}).to_string();

    let (status, kind, reason) = refused("PUT", &format!("/{name}"), Some(&body)).await;

    assert_eq!((status, kind.as_str()), (400, "validation_exception"));
    // How many shards other tests have open changes.
    let head = "Validation Failed: 1: this action would add [1001] total LOCAL_ONLY shards, but this cluster \
                currently has [";
    let tail = "]/[1000] maximum LOCAL_ONLY shards open;";
    let open = reason
        .strip_prefix(head)
        .and_then(|rest| rest.strip_suffix(tail));
    assert!(
        open.is_some_and(|open| open.parse::<u32>().is_ok()),
        "{reason}"
    );
}

#[rstest]
#[case::delete("DELETE", "")]
#[case::close("POST", "/_close")]
#[case::open("POST", "/_open")]
#[tokio::test]
async fn destructive_requests_must_name_their_indices(#[case] method: &str, #[case] end: &str) {
    let name = unique_name("named");
    assert!(put_index(&name, None).await.status().is_success());
    let settings = cluster_settings::lock().await;
    cluster_settings::set("action.destructive_requires_name", &json!(true)).await;

    let refusal = refused(method, &format!("/{name}*{end}"), None).await;

    cluster_settings::set("action.destructive_requires_name", &Value::Null).await;
    drop(settings);
    ok("GET", &format!("/{name}"), None).await;
    delete_index_quietly(&name).await;
    assert_eq!(
        refusal,
        (
            400,
            "illegal_argument_exception".to_owned(),
            "Wildcard expressions or all indices are not allowed".to_owned()
        )
    );
}
