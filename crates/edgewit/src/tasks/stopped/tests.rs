use std::sync::Arc;

use edgewit_core::meter::Meter;
use rstest::rstest;
use serde_json::json;

use super::{DEFAULT_MILLIS, is_late};
use crate::{
    insights::record::Who,
    tasks::{
        Tasks,
        search::{Running, Search, start},
    },
};

fn search(tasks: &Arc<Tasks>, is_part: bool) -> Running {
    let search = if is_part {
        Search::part(
            Arc::<Meter>::default(),
            Box::new(String::new),
            Box::new(|| ()),
        )
    } else {
        Search::whole(Who::default(), Box::new(String::new), Box::new(|| ()))
    };
    start(tasks, search, None)
}

/// Moves the stop of the running searches back by `millis`.
fn stopped_before(tasks: &Tasks, millis: u64) {
    for entry in tasks.entries().values_mut() {
        entry.cancelled = entry.cancelled.map(|at| at - millis);
    }
}

#[test]
fn a_search_that_runs_on_is_counted_while_it_runs_and_after() {
    let tasks = Arc::new(Tasks::new("node-a"));
    let running = [
        search(&tasks, false),
        search(&tasks, true),
        search(&tasks, true),
    ];
    let shown = |whole: [u64; 2], parts: [u64; 2]| {
        let side = |[now, ever]: [u64; 2]| json!({"current_count_post_cancel": now, "total_count_post_cancel": ever});
        json!({"search_task": side(whole), "search_shard_task": side(parts)})
    };
    assert_eq!(tasks.cancel(None, |_, _| true).len(), 3);
    assert_eq!(tasks.stopped(), shown([0, 0], [0, 0]));

    stopped_before(&tasks, 11_000);
    assert_eq!(tasks.stopped(), shown([1, 1], [2, 2]));

    drop(running);
    assert_eq!(tasks.stopped(), shown([0, 1], [0, 2]));
}

#[test]
fn a_search_that_ends_soon_or_that_nobody_stopped_is_not_counted() {
    let tasks = Arc::new(Tasks::new("node-a"));
    let soon = search(&tasks, false);
    tasks.cancel(Some(soon.number), |_, _| true);
    drop(soon);
    drop(search(&tasks, false));

    let shown = tasks.stopped();
    assert_eq!(shown["search_task"]["total_count_post_cancel"], 0);
}

#[rstest]
#[case::just_before(9_999, None)]
#[case::just_then(10_000, Some(true))]
fn whole_seconds_are_compared(#[case] later: u64, #[case] expected: Option<bool>) {
    assert_eq!(DEFAULT_MILLIS, 10_000);
    let tasks = Arc::new(Tasks::new("node-a"));
    let running = search(&tasks, true);
    tasks.cancel(None, |_, _| true);
    let entries = tasks.entries();
    let entry = &entries[&running.number];

    let late = is_late(entry, entry.cancelled.unwrap() + later);

    drop(entries);
    assert_eq!(late, expected);
}
