use rstest::rstest;
use serde_json::{Value, json};

use super::{Listed, Metric, WHOLE, Wanted, live};
use crate::insights::{record::Who, viewer::Viewer};

/// A task that ran for `millis` and used `nanos` and `bytes`; a whole search of the group `g` without a parent.
fn listed(id: &str, parent: Option<&str>, (millis, nanos, bytes): (u64, u64, u64)) -> Listed {
    let is_whole = id.starts_with('w');
    let who = Who {
        group: "g".to_owned(),
        user: Some(("u".to_owned(), vec!["r".to_owned()], vec![])),
        ..Who::default()
    };
    Listed {
        id: id.to_owned(),
        node: "n".to_owned(),
        parent: parent.map(str::to_owned),
        task: json!({
            "action": if is_whole { WHOLE } else { "part" },
            "start_time_in_millis": 5,
            "running_time_in_nanos": millis * 1_000_000,
            "cancelled": id.ends_with('x'),
        }),
        who: is_whole.then_some(who),
        nanos,
        bytes,
    }
}

fn all() -> Vec<Listed> {
    vec![
        listed("w1", None, (9, 0, 0)),
        listed("p1", Some("w1"), (8, 1, 5)),
        listed("w2x", None, (3, 0, 0)),
        listed("p2", Some("w2x"), (2, 7, 1)),
        listed("w3", Some("p1"), (2, 0, 0)),
        listed("p3x", Some("w3"), (1, 2, 1)),
        // Its search is over.
        listed("p4", Some("w9"), (1, 90, 90)),
    ]
}

fn wanted(metric: Metric, size: usize) -> Wanted {
    Wanted {
        metric,
        size,
        is_whole: true,
        with_finished: false,
    }
}

fn ids(shown: &[Value]) -> Vec<&str> {
    let ids = shown.iter().map(|one| one["id"].as_str());
    ids.map(Option::unwrap_or_default).collect()
}

#[rstest]
#[case::latency(Metric::Latency, 9, &["w1", "w2x"])]
#[case::cpu(Metric::Cpu, 9, &["w2x", "w1"])]
#[case::memory(Metric::Memory, 9, &["w1", "w2x"])]
#[case::one(Metric::Cpu, 1, &["w2x"])]
fn the_highest_come_first(#[case] metric: Metric, #[case] size: usize, #[case] expected: &[&str]) {
    assert_eq!(
        ids(&live(
            all(),
            &Viewer::Everything,
            &wanted(metric, size),
            None
        )),
        expected
    );
}

#[rstest]
#[case::its_own("g", 2)]
#[case::another("h", 0)]
fn searches_of_a_group(#[case] group: &str, #[case] count: usize) {
    let shown = live(
        all(),
        &Viewer::Everything,
        &wanted(Metric::Latency, 9),
        Some(group),
    );
    assert_eq!(shown.len(), count);
}

#[rstest]
#[case::own("u", 2)]
#[case::of_another("v", 0)]
fn a_user_sees_the_searches_that_run_for(#[case] name: &str, #[case] count: usize) {
    let viewer = Viewer::Name(name.to_owned());
    let shown = live(all(), &viewer, &wanted(Metric::Latency, 9), None);
    assert_eq!(shown.len(), count);
}

#[test]
fn a_search_has_all_that_is_below_it() {
    let task = |id: &str, action: &str, status: &str, (millis, nanos, bytes): (u64, u64, u64)| {
        json!({
            "task_id": id, "node_id": "n", "action": action, "status": status, "start_time": 5,
            "running_time_nanos": millis * 1_000_000, "cpu_nanos": nanos, "memory_bytes": bytes,
        })
    };
    let shown = live(
        all(),
        &Viewer::Everything,
        &wanted(Metric::Latency, 1),
        None,
    );
    let expected = json!([{
        "id": "w1", "status": "running", "start_time": 5, "wlm_group_id": "g", "total_latency_millis": 9,
        "total_cpu_nanos": 3, "total_memory_bytes": 6, "username": "u", "user_roles": ["r"],
        "coordinator_task": task("w1", WHOLE, "running", (9, 0, 0)),
        "shard_tasks": [
            task("p1", "part", "running", (8, 1, 5)),
            task("w3", WHOLE, "running", (2, 0, 0)),
            task("p3x", "part", "cancelled", (1, 2, 1)),
        ],
    }]);
    assert_eq!(json!(shown), expected);
}

#[test]
fn a_search_below_a_task_that_is_no_search_is_shown() {
    let below = vec![listed("w1", Some("job"), (9, 0, 0))];
    assert_eq!(
        ids(&live(
            below,
            &Viewer::Everything,
            &wanted(Metric::Latency, 9),
            None
        )),
        ["w1"]
    );
}
