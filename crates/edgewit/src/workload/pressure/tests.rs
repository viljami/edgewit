use edgewit_core::{breaker, meter};
use serde_json::{Value, json};

use super::{look::look, *};
use crate::{
    insights::cost::{Costs, Usage},
    workload::{jobs, settings::MODE as MANAGEMENT, tests::keep},
};

/// A node that is always short of processors, with `more` settings.
fn node(more: &Value) -> Node {
    let mut set = json!({
        settings::MODE: "enforced", settings::CPU: "0", settings::BREACHES: "1",
        settings::WHOLE.all: "0", settings::PART.all: "0",
    });
    for (name, value) in more.as_object().expect("an object") {
        set[name] = value.clone();
    }
    let node = Node::default();
    node.settings
        .set_transient(set.as_object().expect("an object"));
    node
}

/// The whole search `number` in `group`, which runs on `node` since `millis` and does nothing.
fn whole(node: &Node, number: u64, group: &str, millis: u64) -> Arc<whole::Task> {
    let since = Instant::now().checked_sub(Duration::from_millis(millis));
    let task = Arc::new(whole::Task {
        id: format!("n:{number}"),
        group: group.to_owned(),
        since: since.expect("the machine runs for longer"),
        costs: Costs::default(),
        halt: Arc::new(Halt::new(Box::new(|| {}))),
        is_named: false.into(),
    });
    let mut pressure = lock(&node.workload.pressure);
    pressure.running.insert(number, Arc::clone(&task));
    task
}

/// Lets `job` ask for `bytes` of memory.
fn ask(job: &jobs::Job, bytes: usize) {
    meter::measured(Arc::clone(&job.meter), || {
        let charge = breaker::Charge::new();
        breaker::grew(bytes);
        let _ = charge.check("test");
    });
}

fn is_stopped(task: &whole::Task) -> bool {
    task.halt.reason().is_some()
}

fn counted(node: &Node, kind: &str) -> Value {
    stats(node)[kind].clone()
}

#[test]
fn a_search_past_its_limits_is_stopped_with_every_reason() {
    let limits = json!({settings::WHOLE.elapsed: "5000", settings::WHOLE.cpu: "1"});
    let node = node(&limits);
    let slow = whole(&node, 1, "", 7000);
    let quick = whole(&node, 2, "", 1000);
    slow.costs.add(Usage {
        node: node.id.clone(),
        number: 3,
        nanos: 2_000_000,
        bytes: 1,
    });
    assert!(look(&node));
    let reason = slow.halt.reason().unwrap_or_default();
    let (start, end) = (
        "cpu usage exceeded [2ms >= 1ms], elapsed time exceeded [7",
        "s >= 5s]",
    );
    assert!(
        reason.starts_with(start) && reason.ends_with(end),
        "{reason}"
    );
    assert!(!is_stopped(&quick));
    assert!(look(&node), "it still runs");
    let whole = counted(&node, "search_task");
    let trackers = &whole["resource_tracker_stats"];
    assert_eq!(whole["cancellation_stats"]["cancellation_count"], 1);
    assert_eq!(trackers["cpu_usage_tracker"]["cancellation_count"], 1);
    assert_eq!(trackers["elapsed_time_tracker"]["cancellation_count"], 1);
    assert_eq!(trackers["heap_usage_tracker"]["cancellation_count"], 0);
    let parts = counted(&node, "search_shard_task");
    assert_eq!(parts["cancellation_stats"]["cancellation_count"], 0);
}

#[test]
fn a_part_past_its_limits_is_stopped_alone() {
    let node = node(&json!({settings::PART.elapsed: "0"}));
    let whole = whole(&node, 1, "", 0);
    let part = jobs::idle(&node, &whole.id, "");
    assert!(look(&node));
    let reason = part.stopped.get().expect("a reason");
    assert!(reason.starts_with("elapsed time exceeded ["), "{reason}");
    assert!(!is_stopped(&whole));
    let parts = counted(&node, "search_shard_task");
    assert_eq!(parts["cancellation_stats"]["cancellation_count"], 1);
}

#[test]
fn a_search_takes_its_parts_along() {
    let node = node(&json!({settings::PART.elapsed: "0"}));
    let whole = whole(&node, 1, "", 100_000);
    let (own, other) = (
        jobs::idle(&node, &whole.id, ""),
        jobs::idle(&node, "n:2", ""),
    );
    look(&node);
    assert!(is_stopped(&whole));
    assert_eq!(
        (own.stopped.get(), other.stopped.get().is_some()),
        (None, true)
    );
}

#[test]
fn only_the_enforced_mode_stops_searches() {
    for (mode, is_named) in [("monitor_only", true), ("disabled", false)] {
        let node = node(&json!({settings::MODE: mode}));
        let task = whole(&node, 1, "", 100_000);
        assert!(look(&node));
        assert!(!is_stopped(&task), "{mode}");
        assert_eq!(
            task.is_named.load(std::sync::atomic::Ordering::Relaxed),
            is_named
        );
        assert_eq!(stats(&node)["mode"], mode);
        let whole = counted(&node, "search_task");
        assert_eq!(whole["cancellation_stats"]["cancellation_count"], 0);
    }
}

#[test]
fn a_node_is_short_after_several_looks() {
    let node = node(&json!({settings::BREACHES: "3"}));
    let task = whole(&node, 1, "", 100_000);
    let stopped = [(); 3].map(|()| {
        look(&node);
        is_stopped(&task)
    });
    assert_eq!(stopped, [false, false, true]);
}

#[test]
fn a_node_with_enough_of_everything_stops_nothing() {
    let node = node(&json!({settings::CPU: "NaN", settings::MEMORY: "1"}));
    let task = whole(&node, 1, "", 100_000);
    assert!(look(&node));
    assert!(!is_stopped(&task));
}

#[test]
fn searches_that_use_little_memory_together_are_not_to_blame() {
    let node = node(&json!({settings::WHOLE.all: "0.05"}));
    let task = whole(&node, 1, "", 100_000);
    look(&node);
    assert!(!is_stopped(&task));
}

#[test]
fn the_searches_of_a_group_are_left_to_it() {
    for (management, expected) in [("enabled", false), ("monitor_only", true)] {
        let node = node(&json!({MANAGEMENT: management, settings::PART.elapsed: "0"}));
        keep(
            &node.workload,
            "g",
            &json!({"resource_limits": {"cpu": 0.9}}),
        );
        let ours = whole(&node, 1, edgewit_workload::DEFAULT_GROUP, 100_000);
        let gone = whole(&node, 2, "gone", 100_000);
        let of_group = whole(&node, 3, "g", 100_000);
        let part = jobs::idle(&node, "n:9", "g");
        look(&node);
        assert!(is_stopped(&ours) && is_stopped(&gone));
        assert_eq!(is_stopped(&of_group), expected, "{management}");
        assert_eq!(part.stopped.get().is_some(), expected, "{management}");
    }
}

#[test]
fn no_more_are_stopped_than_the_pace_allows() {
    let names = settings::WHOLE;
    let node = node(&json!({names.burst: "1", names.rate: "0.0000001", names.ratio: "0.5"}));
    let tasks = [(1, 100_000), (2, 300_000), (3, 200_000)]
        .map(|(number, millis)| whole(&node, number, "", millis));
    let stopped = || tasks.each_ref().map(|task| is_stopped(task));
    look(&node);
    assert_eq!(
        stopped(),
        [false, true, false],
        "the longest one goes first"
    );
    lock(&node.workload.pressure).running.remove(&2);
    look(&node);
    assert_eq!(stopped(), [false, true, false]);
    // Two that are done let one more go.
    done(&node, true, 0, false);
    done(&node, true, 0, false);
    look(&node);
    assert_eq!(stopped(), [false, true, true]);
    let counted = counted(&node, "search_task");
    let expected = json!({"cancellation_count": 2, "cancellation_limit_reached_count": 3});
    assert_eq!(counted["cancellation_stats"], expected);
    assert_eq!(counted["completion_count"], 2);
}

/// On a node short of memory, a search goes that uses twice as much as others did.
#[test]
fn a_search_with_more_memory_than_others_is_stopped() {
    let names = settings::PART;
    let node = node(&json!({
        settings::CPU: "NaN", settings::MEMORY: "0", names.window: "2", names.memory: "0",
    }));
    let part = jobs::idle(&node, "", "");
    ask(&part, 4000);
    done(&node, false, 1000, false);
    look(&node);
    assert_eq!(part.stopped.get(), None, "too few were done before");
    done(&node, false, 3000, true);
    look(&node);
    let reason = part.stopped.get().map(String::as_str);
    assert_eq!(reason, Some("heap usage exceeded [3.9kb >= 0b]"));
    let parts = counted(&node, "search_shard_task");
    let expected = json!({
        "cancellation_count": 1, "current_max_bytes": 4000, "current_avg_bytes": 4000, "rolling_avg_bytes": 2000,
    });
    assert_eq!(
        parts["resource_tracker_stats"]["heap_usage_tracker"],
        expected
    );
    assert_eq!(parts["completion_count"], 1, "one was stopped");
}

/// A whole search used what its parts on this node did, done or not.
#[test]
fn the_numbers_of_what_runs() {
    let node = node(&json!({}));
    let one = whole(&node, 1, "", 4000);
    whole(&node, 2, "", 2000);
    for (at, bytes) in [(node.id.as_str(), 100), ("other", 7)] {
        one.costs.add(Usage {
            node: at.to_owned(),
            number: 9,
            nanos: 8_000_000,
            bytes,
        });
    }
    ask(&jobs::idle(&node, &one.id, ""), 300);
    ask(&jobs::idle(&node, "n:7", ""), 100);
    let trackers = |kind| counted(&node, kind)["resource_tracker_stats"].clone();
    let whole = trackers("search_task");
    let memory = |most, average| {
        json!({
            "cancellation_count": 0, "current_max_bytes": most, "current_avg_bytes": average, "rolling_avg_bytes": 0,
        })
    };
    assert_eq!(whole["heap_usage_tracker"], memory(400, 200));
    assert_eq!(whole["cpu_usage_tracker"]["current_max_millis"], 8);
    let elapsed = &whole["elapsed_time_tracker"];
    let seconds = |name| elapsed[name].as_u64().map(|millis| millis / 1000);
    let shown = (seconds("current_max_millis"), seconds("current_avg_millis"));
    assert_eq!(shown, (Some(4), Some(3)));
    let parts = trackers("search_shard_task");
    assert_eq!(parts["heap_usage_tracker"], memory(300, 200));
}

#[test]
fn a_node_that_looks_away_counts_nothing() {
    let node = node(&json!({settings::MODE: "disabled"}));
    done(&node, true, 5, false);
    assert_eq!(counted(&node, "search_task")["completion_count"], 0);
}

#[test]
fn a_search_inside_of_another_does_not_lower_the_average() {
    let node = node(&json!({}));
    done(&node, true, 6, false);
    done(&node, true, 0, false);
    let whole = counted(&node, "search_task");
    let memory = &whole["resource_tracker_stats"]["heap_usage_tracker"];
    assert_eq!(
        (&memory["rolling_avg_bytes"], &whole["completion_count"]),
        (&json!(6), &json!(2))
    );
}

#[test]
fn a_look_without_searches_is_the_last() {
    let node = node(&json!({settings::BREACHES: "2"}));
    lock(&node.workload.pressure).is_watched = true;
    let task = whole(&node, 1, "", 100_000);
    assert!(look(&node));
    lock(&node.workload.pressure).running.clear();
    assert!(!look(&node));
    let pressure = lock(&node.workload.pressure);
    assert!(!pressure.is_watched);
    assert_eq!(pressure.streaks, (Streak::default(), Streak::default()));
    assert!(!is_stopped(&task));
}
