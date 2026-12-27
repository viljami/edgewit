use edgewit_transform::state::{State, Status};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::{Entry, MAX_BYTES, Stored, change, load};
use crate::node::Node;

fn entry() -> Entry {
    Entry {
        version: 0,
        seq_no: 0,
        transform: json!({"enabled": true, "enabled_at": 1, "metadata_id": null}),
        state: State::default(),
        user: None,
    }
}

fn node() -> (Node, TempDir) {
    let data = tempfile::tempdir().unwrap();
    let node = Node {
        data_dir: data.path().to_owned(),
        ..Node::default()
    };
    (node, data)
}

#[test]
fn a_change_is_stored() {
    let (node, _data) = node();
    assert_eq!(load(&node.data_dir).unwrap(), Stored::default());
    for _ in 0..2 {
        change(&node, |stored| {
            let entry = stored.transforms.get("t").cloned().unwrap_or_else(entry);
            stored.put("t", entry);
            Ok(())
        })
        .unwrap()
        .unwrap();
    }
    let stored = load(&node.data_dir).unwrap();
    let kept = stored.get("t").unwrap();
    assert_eq!((stored.next, kept.version, kept.seq_no), (2, 2, 1));
    assert_eq!(stored.get("x").unwrap_err().status, 404);
}

#[test]
fn a_change_that_makes_the_file_too_large_is_refused() {
    let (node, _data) = node();
    let large = |stored: &mut Stored| {
        let mut entry = entry();
        entry.transform["description"] = json!("x".repeat(MAX_BYTES));
        stored.put("t", entry);
        Ok(())
    };
    let refusal = change(&node, large).unwrap().unwrap_err();
    assert_eq!(refusal.status, 400);
    assert_eq!(load(&node.data_dir).unwrap(), Stored::default());
}

/// As in OpenSearch, the first run is a new version for the id of the state, and the end of one that is not continuous
/// another.
#[test]
fn a_run_that_ends_turns_its_transform_off() {
    let mut stored = Stored::default();
    let first = stored.put("t", entry()).clone();
    let mut state = State {
        metadata_id: Some("m".to_owned()),
        last_updated_at: 7,
        ..State::default()
    };
    let seq_no = stored.finish("t", first, state.clone(), false);
    let running = stored.get("t").unwrap().clone();
    assert_eq!(
        (seq_no, running.version, running.is_enabled()),
        (1, 2, true)
    );
    assert_eq!(running.transform["metadata_id"], "m");

    state.status = Status::Started;
    let seq_no = stored.finish("t", running, state.clone(), false);
    let running = stored.get("t").unwrap().clone();
    assert_eq!((seq_no, running.version), (1, 2));
    assert_eq!(running.state, state);

    state.status = Status::Finished;
    let seq_no = stored.finish("t", running, state, true);
    let ended = stored.get("t").unwrap();
    assert_eq!((seq_no, ended.version, ended.is_enabled()), (2, 3, false));
    assert_eq!(ended.transform["enabled_at"], Value::Null);
    assert_eq!(ended.transform["updated_at"], 7);
}
