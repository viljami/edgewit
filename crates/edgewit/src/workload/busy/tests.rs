use std::collections::HashMap;

use rstest::rstest;

use super::{
    settings::{CPU_MODE, INDEXING_CPU, IO_MODE, MODE, SEARCH_CPU, SEARCH_IO},
    *,
};

/// A node with `set`, whose processors are used to 50 percent and whose disk is to 20.
fn node(set: &[(&str, &str)]) -> Control {
    let set: HashMap<&str, &str> = set.iter().copied().collect();
    let control = Control::default();
    control.set(Rules::read(|name| set.get(name).map(ToString::to_string)));
    *lock(&control.usage) = Usage::with(50, 20);
    control
}

fn refusal(control: &Control, work: Work) -> Option<String> {
    control.admit(work).err().map(|refused| refused.reason)
}

const CPU: &str = "CPU usage admission controller rejected the request for action \
                   [indices:data/read/search[phase/query]] as CPU limit reached for action-type [SEARCH]";
const IO: &str = "IO usage admission controller rejected the request for action \
                  [indices:data/read/search[phase/query]] as IO limit reached for action-type [SEARCH]";

#[rstest]
#[case::off(&[(SEARCH_CPU, "0")], None)]
#[case::under_the_limit(&[(MODE, "enforced"), (SEARCH_CPU, "51")], None)]
#[case::at_the_limit(&[(MODE, "enforced"), (SEARCH_CPU, "50")], Some(CPU))]
#[case::default_limit(&[(MODE, "enforced")], None)]
#[case::other_work(&[(MODE, "enforced"), (INDEXING_CPU, "0")], None)]
#[case::disk(&[(MODE, "Enforced"), (SEARCH_IO, "20")], Some(IO))]
#[case::processors_first(&[(MODE, "enforced"), (SEARCH_IO, "0"), (SEARCH_CPU, "0")], Some(CPU))]
#[case::only_counted(&[(MODE, "monitor_only"), (SEARCH_CPU, "0")], None)]
#[case::not_for_the_processors(&[(MODE, "enforced"), (CPU_MODE, "disabled"), (SEARCH_CPU, "0")], None)]
#[case::only_for_the_processors(&[(CPU_MODE, "enforced"), (SEARCH_CPU, "0")], Some(CPU))]
#[case::only_for_the_disk(&[(IO_MODE, "enforced"), (SEARCH_CPU, "0"), (SEARCH_IO, "0")], Some(IO))]
fn a_busy_node_refuses_a_search(#[case] set: &[(&str, &str)], #[case] expected: Option<&str>) {
    assert_eq!(refusal(&node(set), Work::Search).as_deref(), expected);
}

#[test]
fn a_busy_node_refuses_a_write() {
    let control = node(&[(MODE, "enforced"), (INDEXING_CPU, "10")]);
    let expected = "CPU usage admission controller rejected the request for action [indices:data/write/bulk[s][p]] as \
                    CPU limit reached for action-type [INDEXING]";
    let refused = control.admit(Work::Indexing).unwrap_err();
    assert_eq!(refused.reason, expected);
    assert_eq!(refused.kind, ErrorKind::RejectedExecutionException);
}

#[test]
fn a_node_that_does_not_know_its_use_refuses_nothing() {
    let control = node(&[(MODE, "enforced"), (SEARCH_CPU, "0"), (SEARCH_IO, "0")]);
    *lock(&control.usage) = Usage::default();
    assert_eq!(refusal(&control, Work::Search), None);
}

#[rstest]
#[case::enforced("enforced", json!({"search": 2, "indexing": 1}), json!({}))]
#[case::monitored("monitor_only", json!({"search": 2, "indexing": 1}), json!({"search": 2}))]
#[case::off("disabled", json!({}), json!({}))]
fn what_is_refused_or_would_be_is_counted(
    #[case] mode: &str,
    #[case] cpu: Value,
    #[case] io: Value,
) {
    let all = [
        (MODE, mode),
        (SEARCH_CPU, "0"),
        (SEARCH_IO, "0"),
        (INDEXING_CPU, "0"),
    ];
    let control = node(&all);
    for work in [Work::Search, Work::Search, Work::Indexing] {
        let _ = control.admit(work);
    }
    let expected = json!({
        "global_cpu_usage": {"transport": {"rejection_count": cpu}},
        "global_io_usage": {"transport": {"rejection_count": io}},
    });
    assert_eq!(control.stats(), expected);
}
