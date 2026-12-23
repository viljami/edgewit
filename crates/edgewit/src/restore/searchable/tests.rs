use rstest::rstest;
use serde_json::json;

use super::*;

#[rstest]
#[case::absent(json!({}), false)]
#[case::local(json!({"storage_type": "local"}), false)]
#[case::remote(json!({"storage_type": "remote_snapshot"}), true)]
fn a_restore_says_where_the_index_is_read_from(#[case] body: Value, #[case] searched: bool) {
    assert_eq!(asked(&body).unwrap(), searched);
}

#[rstest]
#[case::a_name(json!("bogus"), "Invalid storage_type: bogus")]
#[case::a_number(json!(1), "Invalid storage_type: 1")]
fn another_storage_type_is_refused(#[case] kind: Value, #[case] reason: &str) {
    let refused = asked(&json!({"storage_type": kind})).unwrap_err();
    assert_eq!(refused.reason, reason);
}

fn info() -> Info {
    serde_json::from_value(json!({
        "snapshot": "s1", "uuid": "u1", "indices": {}, "include_global_state": false, "shards_total": 0,
        "shards_failed": 0, "start_time_in_millis": 0, "end_time_in_millis": 0,
    }))
    .unwrap()
}

fn node(roles: &[&str]) -> Node {
    Node {
        roles: roles.iter().map(|role| (*role).to_owned()).collect(),
        ..Node::default()
    }
}

#[test]
fn a_node_with_the_warm_role_is_needed() {
    let allowed = |roles: &[&str]| check((&node(roles), None), ("r", &info()), &json!({}));
    assert!(allowed(&["data", "warm"]).is_ok());
    let refused = allowed(&["data"]).unwrap_err().reason;
    assert!(
        refused.contains("needs a node with the [warm] role"),
        "{refused}"
    );
}

#[rstest]
#[case::flat(json!({"index_settings": {"index.number_of_shards": 3}}), "modify")]
#[case::short(json!({"index_settings": {"number_of_shards": 3}}), "modify")]
#[case::nested(json!({"index_settings": {"index": {"number_of_shards": 3}}}), "modify")]
#[case::ignored(json!({"ignore_index_settings": "index.number_of_shards"}), "remove")]
fn the_shards_are_those_of_the_snapshot(#[case] body: Value, #[case] does: &str) {
    let refused = check((&node(&["warm"]), None), ("r", &info()), &body).unwrap_err();
    assert_eq!(
        refused.reason,
        format!(
            "[r:s1/u1] cannot {does} UnmodifiableOnRestore setting [index.number_of_shards] on restore"
        )
    );
    let replicas =
        json!({"index_settings": {"index.number_of_replicas": 0}, "ignore_index_settings": ["x"]});
    assert!(check((&node(&["warm"]), None), ("r", &info()), &replicas).is_ok());
}
