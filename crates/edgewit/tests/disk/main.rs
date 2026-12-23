//! What a node asks of its disk (spec §3): each write is synced before it is acknowledged, and a full disk loses no
//! acknowledged write. `kill -9` cannot show a missing sync, since the page cache outlives the process, so the node
//! runs with `disk.c` preloaded, which writes down its calls and can fail its writes.

#![cfg(target_os = "linux")]

mod calls;
mod node;
mod snapshots;

use std::fs;

use serde_json::{Value, json};

use calls::{synced, unsafe_removals, unsynced};
use node::Node;

/// Settings that leave every refresh to the test.
fn no_refresh() -> Value {
    json!({"settings": {"index.refresh_interval": "-1"}})
}

/// Each request is acknowledged only once what it wrote, and the name it wrote it under, is on disk (D1, D2).
#[test]
fn every_acknowledged_change_is_synced() {
    let node = Node::start();
    let bulk = "{\"index\":{\"_id\":\"2\"}}\n{\"n\":2}\n{\"delete\":{\"_id\":\"1\"}}\n";
    let requests = [
        ("PUT", "/logs", no_refresh().to_string()),
        ("PUT", "/logs/_doc/1", json!({"n": 1}).to_string()),
        (
            "POST",
            "/logs/_update/1",
            json!({"doc": {"n": 3}}).to_string(),
        ),
        ("POST", "/logs/_bulk", bulk.to_owned()),
        ("DELETE", "/logs/_doc/2", String::new()),
        (
            "PUT",
            "/logs/_mapping",
            json!({"properties": {"at": {"type": "date"}}}).to_string(),
        ),
        (
            "PUT",
            "/_index_template/t",
            json!({"index_patterns": ["t-*"]}).to_string(),
        ),
        (
            "PUT",
            "/_cluster/settings",
            json!({"persistent": {"search.max_buckets": 10}}).to_string(),
        ),
        ("POST", "/logs/_refresh", String::new()),
        ("PUT", "/logs/_doc/3", json!({"n": 3}).to_string()),
    ];

    for (method, path, body) in requests {
        let before = node.calls().len();
        node.ok(method, path, &body);

        let calls = node.calls();
        assert!(
            synced(&calls[before..]) > 0,
            "{method} {path} synced nothing"
        );
        assert_eq!(unsynced(&calls), [""; 0], "after {method} {path}");
    }
}

/// A WAL segment goes only after the index commit that covers its records is on disk (D5).
#[test]
fn the_wal_is_removed_only_behind_a_synced_commit() {
    let node = Node::start();
    node.ok("PUT", "/logs", &no_refresh().to_string());
    for n in 0..3 {
        node.ok(
            "PUT",
            &format!("/logs/_doc/{n}"),
            &json!({"n": n}).to_string(),
        );
        node.ok("POST", "/logs/_refresh", "");
    }

    let (removed, unsafe_ones) = unsafe_removals(&node.calls());

    assert_eq!(removed, 3);
    assert_eq!(unsafe_ones, [""; 0]);
}

/// The documents of ids `ids` that the node does not hold.
fn missing(node: &Node, ids: &[String]) -> Vec<String> {
    ids.iter()
        .filter(|id| node.send("GET", &format!("/logs/_doc/{id}"), "").0 != 200)
        .cloned()
        .collect()
}

fn write(node: &Node, id: &str) -> u16 {
    let body = json!({"text": id.repeat(100)}).to_string();
    node.send("PUT", &format!("/logs/_doc/{id}"), &body).0
}

/// A write that fails on a full disk leaves half a record in the WAL. The writes after it are acknowledged, so a crash
/// must not lose them behind it.
#[test]
fn writes_after_a_full_disk_survive_kill_9() {
    let mut node = Node::start();
    node.ok("PUT", "/logs", &no_refresh().to_string());
    assert_eq!(write(&node, "before"), 201);
    node.disk_full(true);
    assert_eq!(write(&node, "during"), 500);
    node.disk_full(false);
    assert_eq!(write(&node, "after"), 201);

    node.kill_and_start();

    assert_eq!(
        missing(&node, &["before", "after"].map(String::from)),
        [""; 0]
    );
}

/// Refreshes go on while the disk is full and after: the first that succeeds removes the WAL, so its commit must hold
/// the writes the failed ones could not commit.
#[test]
fn refreshes_that_fail_on_a_full_disk_lose_no_write() {
    let mut node = Node::start();
    node.ok("PUT", "/logs", &no_refresh().to_string());
    let ids: Vec<String> = (0..20).map(|n| format!("d{n}")).collect();
    for id in &ids {
        assert_eq!(write(&node, id), 201);
    }
    node.disk_full(true);
    for _ in 0..3 {
        assert_eq!(node.send("POST", "/logs/_refresh", "").0, 500);
    }
    node.disk_full(false);

    node.ok("POST", "/logs/_refresh", "");

    assert_eq!(missing(&node, &ids), [""; 0]);
    let count = node.ok("GET", "/logs/_count", "");
    assert_eq!(count["count"], 20);
    node.kill_and_start();
    assert_eq!(missing(&node, &ids), [""; 0]);
}

/// A flipped bit in the middle of the WAL is not a torn end: the writes behind it were acknowledged, so the node says
/// so and leaves the file alone until someone moves it away.
#[test]
fn a_node_does_not_start_on_a_damaged_wal() {
    let mut node = Node::start();
    node.ok("PUT", "/logs", &no_refresh().to_string());
    for id in ["a", "b", "c"] {
        assert_eq!(write(&node, id), 201);
    }
    node.kill();
    let wal = node.wal();
    let mut bytes = fs::read(&wal).expect("the log");
    bytes[20] ^= 1;
    fs::write(&wal, &bytes).expect("damage the log");

    let said = node.refusal_to_start();

    let expected = format!(
        "index [logs] shard [0]: the write-ahead log {} is damaged at offset 0",
        wal.display()
    );
    assert!(said.contains(&expected), "{said}");
    assert_eq!(fs::read(&wal).expect("the log"), bytes);

    fs::rename(&wal, wal.with_extension("damaged")).expect("move the log away");
    node.start_again();
    assert_eq!(write(&node, "d"), 201);
}
