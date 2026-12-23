//! `kill -9` while a snapshot is taken (ADR 0171): it ends with the process, what it lacks is said, and the next one is
//! whole.

use std::{thread::sleep, time::Duration};

use serde_json::{Value, json};

use crate::node::Node;

const INDICES: usize = 30;

fn restore(node: &Node, name: &str) -> (u16, Value) {
    let body = json!({"rename_pattern": "^", "rename_replacement": format!("{name}-")});
    let path = format!("/_snapshot/backups/{name}/_restore?wait_for_completion=true");
    node.send("POST", &path, &body.to_string())
}

#[test]
fn a_snapshot_cut_short_by_kill_9_ends_and_the_next_one_is_whole() {
    let mut node = Node::start();
    for n in 0..INDICES {
        node.ok(
            "PUT",
            &format!("/i{n}/_doc/1"),
            &json!({"n": n}).to_string(),
        );
    }
    let backups = json!({"type": "fs", "settings": {"location": "b"}});
    node.ok("PUT", "/_snapshot/backups", &backups.to_string());

    let mut cut = 0;
    for round in 0..5 {
        let name = format!("s{round}");
        let body = json!({"indices": "i*"}).to_string();
        node.ok("PUT", &format!("/_snapshot/backups/{name}"), &body);
        sleep(Duration::from_millis(2 * round));
        node.kill_and_start();

        let found = node.ok("GET", &format!("/_snapshot/backups/{name}"), "");
        let state = &found["snapshots"][0]["state"];
        let (status, answer) = restore(&node, &name);
        if state == "SUCCESS" {
            assert_eq!(status, 200, "{answer}");
            assert_eq!(answer["snapshot"]["shards"]["failed"], 0);
        } else {
            assert_eq!(state, "PARTIAL", "{found}");
            let reason = answer["error"]["reason"].as_str().unwrap_or_default();
            assert!(reason.contains("wasn't fully snapshotted"), "{answer}");
            cut += 1;
        }
    }
    assert!(cut > 0, "every snapshot was done before the kill");

    node.ok(
        "PUT",
        "/_snapshot/backups/last?wait_for_completion=true",
        r#"{"indices": "i*"}"#,
    );
    let (status, answer) = restore(&node, "last");
    assert_eq!(status, 200, "{answer}");
    node.ok("POST", "/last-*/_refresh", "");
    assert_eq!(node.ok("GET", "/last-*/_count", "")["count"], INDICES);
}
