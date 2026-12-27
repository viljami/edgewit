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

const PER_NODE: &str = "cluster.routing.allocation.total_shards_per_node";
const INDEX_PER_NODE: &str = "index.routing.allocation.total_shards_per_node";

#[rstest]
#[case::below_minus_one(json!(-2), "Failed to parse value [-2] for setting [{}] must be >= -1")]
#[case::word(json!("x"), "Failed to parse value [x] for setting [{}]")]
#[case::fraction(json!(1.5), "Failed to parse value [1.5] for setting [{}]")]
#[tokio::test]
async fn shards_per_node_is_a_whole_number_from_minus_one(
    #[case] value: Value,
    #[case] reason: &str,
) {
    let cluster = json!({"persistent": {PER_NODE: value}}).to_string();
    let index = json!({"settings": {INDEX_PER_NODE: value}}).to_string();
    let path = format!("/{}", unique_name("per-node"));

    let of_cluster = refused("PUT", "/_cluster/settings", Some(&cluster)).await;
    let of_index = refused("PUT", &path, Some(&index)).await;

    let expected = |name: &str| {
        let kind = "illegal_argument_exception".to_owned();
        (400, kind, reason.replace("{}", name))
    };
    assert_eq!(of_cluster, expected(PER_NODE));
    assert_eq!(of_index, expected(INDEX_PER_NODE));
}

#[tokio::test]
async fn an_index_limit_of_shards_per_node_is_shown_and_changes_on_an_open_index() {
    let name = unique_name("per-node");
    let body = json!({"settings": {"number_of_replicas": 0, INDEX_PER_NODE: 2}});
    assert!(put_index(&name, Some(&body)).await.status().is_success());
    let path = format!("/{name}/_settings?flat_settings=true");
    let shown = |settings: Value| settings[&name]["settings"][INDEX_PER_NODE].clone();

    let created = shown(ok("GET", &path, None).await);
    let change = json!({INDEX_PER_NODE: 3}).to_string();
    ok("PUT", &format!("/{name}/_settings"), Some(&change)).await;
    let changed = shown(ok("GET", &path, None).await);

    delete_index_quietly(&name).await;
    assert_eq!((created, changed), (json!("2"), json!("3")));
}

/// `index.routing.{allocation,rebalance}.enable` (ADR 0308).
#[rstest]
#[case::a_word(json!("x"), "X")]
#[case::empty(json!(""), "")]
#[case::a_number(json!(1), "1")]
#[case::replicas_are_not_allocated_alone(json!("some"), "SOME")]
#[tokio::test]
async fn an_index_enables_only_known_copies(#[case] value: Value, #[case] shown: &str) {
    for kind in ["allocation", "rebalance"] {
        let setting = format!("index.routing.{kind}.enable");
        let body = json!({"settings": {setting: value}}).to_string();
        let refusal = refused("PUT", &format!("/{}", unique_name("enable")), Some(&body)).await;
        let reason = format!("Illegal {kind}.enable value [{shown}]");
        let kind = "illegal_argument_exception".to_owned();
        assert_eq!(refusal, (400, kind, reason));
    }
}

#[tokio::test]
async fn what_an_index_enables_is_shown_as_given_and_changes_on_an_open_index() {
    let name = unique_name("enable");
    let (allocation, rebalance) = (
        "index.routing.allocation.enable",
        "index.routing.rebalance.enable",
    );
    let body = json!({"settings": {"number_of_replicas": 0, allocation: "PRIMARIES", rebalance: "replicas"}});
    assert!(put_index(&name, Some(&body)).await.status().is_success());
    let path = format!("/{name}/_settings?flat_settings=true&include_defaults=true");
    let shown = |settings: &Value, part: &str| {
        let settings = &settings[&name][part];
        [allocation, rebalance].map(|key| settings[key].clone())
    };
    let created = ok("GET", &path, None).await;
    let change = json!({allocation: null, rebalance: "none"}).to_string();
    ok("PUT", &format!("/{name}/_settings"), Some(&change)).await;
    let changed = ok("GET", &path, None).await;
    delete_index_quietly(&name).await;
    assert_eq!(
        shown(&created, "settings"),
        [json!("PRIMARIES"), json!("replicas")]
    );
    assert_eq!(shown(&changed, "settings"), [Value::Null, json!("none")]);
    assert_eq!(shown(&changed, "defaults"), [json!("all"), Value::Null]);
}
