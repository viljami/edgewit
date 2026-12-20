use rstest::rstest;
use serde_json::json;

use super::{Reroute, parse};

#[test]
fn commands_are_read_in_order() {
    let body = json!({"commands": [
        {"move": {"index": "logs", "shard": 0, "from_node": "n1", "to_node": "n2"}},
        {"allocate_empty_primary": {"index": "logs", "shard": "1", "node": "n3", "accept_data_loss": true}},
    ]});
    let commands = parse(body.to_string().as_bytes()).unwrap();
    assert_eq!(
        commands,
        [
            Reroute::Move {
                index: "logs".to_owned(),
                shard: 0,
                from: "n1".to_owned(),
                to: "n2".to_owned(),
            },
            Reroute::AllocateEmptyPrimary {
                index: "logs".to_owned(),
                shard: 1,
                node: "n3".to_owned(),
                accept_data_loss: true,
            },
        ]
    );
    assert!(parse(b"").unwrap().is_empty());
}

#[rstest]
#[case::unknown_command(json!({"commands": [{"swap": {}}]}), "[cluster_reroute] unknown allocation command [swap]")]
#[case::unknown_field(
    json!({"commands": [{"cancel": {"index": "logs", "shard": 0, "node": "n1", "force": true}}]}),
    "[cancel] command does not support field [force]"
)]
#[case::missing_parameter(
    json!({"commands": [{"allocate_replica": {"index": "logs", "shard": 0}}]}),
    "[allocate_replica] command missing the node parameter"
)]
#[case::unknown_top_level_field(json!({"command": []}), "[cluster_reroute] unknown field [command]")]
fn bad_commands_are_refused(#[case] body: serde_json::Value, #[case] reason: &str) {
    let err = parse(body.to_string().as_bytes()).unwrap_err();
    assert_eq!(err.reason, reason);
}
