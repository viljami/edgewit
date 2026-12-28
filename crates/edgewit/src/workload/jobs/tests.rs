use std::sync::mpsc;

use edgewit_core::stop;
use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::workload::{tally::Counts, tests::keep};

/// A node with the groups `g`, which has `fields`, and `h`.
fn node(fields: &Value) -> Arc<Node> {
    let node = Arc::new(Node::default());
    let set = json!({settings::MODE: "enabled", settings::INTERVAL: "1000"});
    node.settings
        .set_transient(set.as_object().expect("an object"));
    let mut all = json!({"resource_limits": {"cpu": 0.001}});
    for (key, value) in fields.as_object().expect("an object") {
        all[key] = value.clone();
    }
    keep(&node.workload, "g", &all);
    keep(
        &node.workload,
        "h",
        &json!({"resource_limits": {"cpu": 0.1}}),
    );
    node
}

/// A search of the group `group` on `node`, without its watch.
fn started(node: &Arc<Node>, group: &str) -> (Started, Signal) {
    let stop = Signal::default();
    let job = Arc::new(Job {
        group: group.to_owned(),
        parent: None,
        meter: Arc::default(),
        since: Instant::now(),
        stop: stop.clone(),
        stopped: OnceLock::new(),
        is_named: AtomicBool::new(false),
    });
    let mut jobs = lock(&node.workload.jobs);
    jobs.last += 1;
    let number = jobs.last;
    jobs.running.insert(number, Arc::clone(&job));
    jobs.is_watched = true;
    let started = Started {
        costs: Costs::default(),
        node: Arc::clone(node),
        number,
        job,
        max_buckets: None,
        listed: None,
    };
    (started, stop)
}

/// Uses the processor for `time`, unless the search is stopped.
fn work(time: Duration) {
    let since = Instant::now();
    while since.elapsed() < time && !stop::now() {
        std::hint::spin_loop();
    }
}

fn counts(node: &Node, group: &str) -> Counts {
    node.workload.counts()[group]
}

/// What the look at a node finds while a search of `g` works.
fn look_at(node: &Arc<Node>) -> (Counts, Result<(), OpenSearchError>) {
    let (search, stop) = started(node, "g");
    let watched = search.watched();
    let (is_busy, waits) = mpsc::channel();
    let runs = std::thread::spawn(move || {
        search.run(|| {
            stop::listening(&stop, || {
                work(Duration::from_millis(30));
                let _ = is_busy.send(());
                work(Duration::from_millis(300));
            });
        });
    });
    waits.recv().expect("it works");
    assert!(look(node));
    let seen = counts(node, "g");
    runs.join().expect("no panic");
    (seen, watched.check())
}

#[rstest]
#[case::enforced(json!({}), true)]
#[case::soft(json!({"resiliency_mode": "soft"}), false)]
#[case::monitored(json!({"resiliency_mode": "monitor"}), false)]
#[case::of_memory(json!({"resource_limits": {"memory": 0.5}}), false)]
fn a_search_past_the_limit_of_its_group_is_stopped(
    #[case] fields: Value,
    #[case] is_stopped: bool,
) {
    let node = node(&fields);
    let (seen, checked) = look_at(&node);
    let stopped = u64::from(is_stopped);
    assert!(seen.cpu.current_usage > 0.0);
    assert_eq!(
        (seen.total_cancellations, seen.cpu.cancellations),
        (stopped, stopped)
    );
    assert_eq!(seen.memory.cancellations, 0);
    let reason = format!(
        "cancelled task with reason: WorkloadGroup ID : g breached the resource limit: ({} > 0.001) for resource type \
         : cpu",
        seen.cpu.current_usage
    );
    let refused = checked.map_err(OpenSearchError::body).err();
    let cause = refused.map(|body| body["error"]["caused_by"]["reason"].clone());
    assert_eq!(cause, is_stopped.then(|| reason.into()));
    assert_eq!(counts(&node, "g").total_completions, 1);
    assert_eq!(counts(&node, "h"), Counts::default());
}

#[test]
fn a_node_that_only_counts_stops_nothing() {
    let node = node(&json!({}));
    let set = json!({settings::MODE: "monitor_only"});
    node.settings
        .set_transient(set.as_object().expect("an object"));
    let (seen, checked) = look_at(&node);
    assert!(seen.cpu.current_usage > 0.0);
    assert!(checked.is_ok());
    let set = json!({settings::MODE: "disabled"});
    node.settings
        .set_transient(set.as_object().expect("an object"));
    assert_eq!(look_at(&node).0.cpu.current_usage.to_bits(), 0);
}

#[test]
fn the_searches_are_forgotten_when_they_are_done() {
    let node = node(&json!({}));
    assert!(look_at(&node).1.is_err(), "it is past its limit");
    assert!(!look(&node), "nothing runs");
    assert_eq!(counts(&node, "g").cpu.current_usage.to_bits(), 0);
    let jobs = lock(&node.workload.jobs);
    assert!(!jobs.is_watched && jobs.running.is_empty());
}

/// The most expensive ones go first, and no more than are too many.
#[test]
fn as_few_searches_are_stopped_as_will_do() {
    let node = node(&json!({"resource_limits": {"memory": 0.5}}));
    let all = whole(Resource::Memory);
    assert!(all.is_finite());
    let part = |part: u64| memory::total().unwrap_or_default() / part;
    let searches: Vec<_> = [part(10), part(2), part(4)]
        .into_iter()
        .map(|bytes| {
            let (search, stop) = started(&node, "g");
            meter::measured(Arc::clone(&search.job.meter), || {
                let charge = breaker::Charge::new();
                breaker::grew(usize::try_from(bytes).unwrap_or(usize::MAX));
                let _ = charge.check("test");
            });
            (search, stop)
        })
        .collect();
    let jobs: Vec<Arc<Job>> = searches
        .iter()
        .map(|(search, _)| Arc::clone(&search.job))
        .collect();
    let jobs: Vec<&Arc<Job>> = jobs.iter().collect();
    let group = node.workload.group("g").expect("a group");
    let tally = node.workload.tally("g");
    tally.counts().memory.current_usage = 0.85;
    enforce(&node, &group, &jobs);
    let stopped: Vec<bool> = jobs.iter().map(|job| job.stopped.get().is_some()).collect();
    assert_eq!(stopped, [false, true, false]);
    assert_eq!(counts(&node, "g").memory.cancellations, 1);
    enforce(&node, &group, &jobs);
    assert_eq!(
        counts(&node, "g").memory.cancellations,
        1,
        "it is stopped once"
    );
}

#[rstest]
#[case::idle((0, 0), (10, 100), false)]
#[case::busy((100, 1000), (190, 1100), true)]
#[case::almost((100, 1000), (189, 1100), false)]
#[case::same_look((100, 1000), (100, 1000), false)]
fn a_machine_is_busy_when_its_processors_are(
    #[case] before: (u64, u64),
    #[case] now: (u64, u64),
    #[case] expected: bool,
) {
    assert_eq!(is_busy(before, now), expected);
}

#[test]
fn a_soft_group_is_limited_while_the_node_has_too_much_to_do() {
    let node = node(&json!({"resiliency_mode": "soft"}));
    assert!(!lock(&node.workload.jobs).is_in_duress());
    lock(&node.workload.jobs).streak = (2, 3);
    assert!(!lock(&node.workload.jobs).is_in_duress());
    lock(&node.workload.jobs).streak = (3, 3);
    assert!(lock(&node.workload.jobs).is_in_duress());
    let (search, _stop) = started(&node, "g");
    let watched = search.watched();
    let group = node.workload.group("g").expect("a group");
    node.workload.tally("g").counts().cpu.current_usage = 1.0;
    enforce(&node, &group, &[&search.job]);
    assert!(watched.check().is_err());
}
