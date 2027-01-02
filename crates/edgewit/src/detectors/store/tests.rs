use std::fs;

use edgewit_core::catalog::Catalog;
use serde_json::json;

use super::*;

/// A detector that `task` belongs to.
fn entry(live: Option<Task>, past: Option<Task>) -> Entry {
    let detector = json!({
        "name": "d", "time_field": "t", "indices": ["i"],
        "detection_interval": {"period": {"interval": 2, "unit": "Minutes"}},
        "window_delay": {"period": {"interval": 1, "unit": "Seconds"}}
    });
    Entry {
        version: 0,
        seq_no: 0,
        detector,
        user: None,
        since: 0,
        job: None,
        live,
        past,
    }
}

fn node() -> (tempfile::TempDir, Node) {
    let dir = tempfile::tempdir().expect("a directory");
    let node = Node {
        data_dir: dir.path().to_owned(),
        ..Node::default()
    };
    (dir, node)
}

fn task(id: &str) -> Task {
    Task::new(id.to_owned(), json!({}), None, 5)
}

#[test]
fn changes_are_numbered_and_kept_in_a_file() {
    let (dir, node) = node();
    for name in ["a", "b", "a"] {
        let put = change(&node, Purpose::Detect, |stored| {
            Ok(stored.put(name, entry(None, None)).seq_no)
        });
        assert!(put.expect("a file").is_ok());
    }
    let stored = load(dir.path(), Purpose::Detect).expect("the detectors");
    assert_eq!(
        (
            stored.next,
            stored.detectors["b"].seq_no,
            stored.detectors["a"].seq_no
        ),
        (3, 1, 2)
    );
    assert_eq!(
        stored.get("x").expect_err("a refusal").reason,
        "Can't find config with id: x"
    );
}

#[test]
fn a_refused_change_changes_nothing() {
    let (dir, node) = node();
    let refused = change(&node, Purpose::Detect, |stored| {
        stored.put("a", entry(None, None));
        Err::<(), _>(Refusal::bad("no"))
    });
    assert_eq!(refused.expect("a file"), Err(Refusal::bad("no")));
    assert!(!dir.path().join(file(Purpose::Detect)).exists());
}

#[test]
fn a_damaged_file_is_an_error() {
    let dir = tempfile::tempdir().expect("a directory");
    let path = dir.path().join(file(Purpose::Detect));
    fs::create_dir_all(path.parent().expect("a directory")).expect("a directory");
    fs::write(path, "{").expect("a file");
    let err = load(dir.path(), Purpose::Detect)
        .expect_err("an error")
        .to_string();
    assert!(
        err.starts_with("_anomaly_detection/detectors.json is damaged"),
        "{err}"
    );
}

#[test]
fn detectors_have_to_fit_in_their_file() {
    let (_dir, node) = node();
    let mut large = entry(None, None);
    large.detector["description"] = json!("x".repeat(MAX_BYTES));
    let refused = change(&node, Purpose::Detect, move |stored| {
        Ok(stored.put("a", large).version)
    });
    let reason = "All detectors together would have more than 10485760 bytes";
    assert_eq!(refused.expect("a file"), Err(Refusal::bad(reason)));
}

#[test]
fn a_task_is_changed_while_it_is_on() {
    let (dir, node) = node();
    let catalog = Catalog::open(dir.path()).expect("a catalog");
    let engine = Engine::new(Arc::new(catalog), dir.path(), 15 << 20);
    let stored = change(&node, Purpose::Detect, |stored| {
        stored.put("a", entry(Some(task("live")), Some(task("past"))));
        Ok(())
    });
    assert_eq!(stored.expect("a file"), Ok(()));
    let end = |task: &mut Task| task.end(edgewit_detector::task::State::Stopped, None, 9);
    for id in ["live", "past"] {
        assert_eq!(record((&engine, &node), Purpose::Detect, id, end), Ok(true));
        assert_eq!(
            record((&engine, &node), Purpose::Detect, id, end),
            Ok(false),
            "it is over"
        );
    }
    assert_eq!(
        record((&engine, &node), Purpose::Detect, "x", end),
        Ok(false)
    );
}

#[test]
fn a_job_shows_when_it_was_on() {
    let mut entry = entry(None, None);
    assert_eq!((entry.on_since(), entry.show_job("a")), (None, None));
    entry.job = Some(Job {
        enabled: 5,
        disabled: None,
    });
    let mut expected = json!({
        "name": "a", "type": "AD", "enabled": true, "enabled_time": 5, "last_update_time": 5,
        "schedule": {"interval": {"start_time": 5, "period": 2, "unit": "Minutes"}},
        "window_delay": {"period": {"interval": 1, "unit": "Seconds"}}, "lock_duration_seconds": 120
    });
    assert_eq!(
        (entry.on_since(), entry.show_job("a")),
        (Some(5), Some(expected.clone()))
    );
    entry.job = Some(Job {
        enabled: 5,
        disabled: Some(9),
    });
    entry.detector["result_index"] = json!("opensearch-ad-plugin-result-x");
    for (name, value) in [
        ("enabled", json!(false)),
        ("last_update_time", json!(9)),
        ("disabled_time", json!(9)),
        ("result_index", json!("opensearch-ad-plugin-result-x")),
    ] {
        expected[name] = value;
    }
    assert_eq!(
        (entry.on_since(), entry.show_job("a")),
        (None, Some(expected))
    );
}
