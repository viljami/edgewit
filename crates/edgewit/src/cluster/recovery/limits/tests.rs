use std::time::Instant;

use rstest::rstest;
use serde_json::{Value, json};

use edgewit_cluster::state::copying::AT_ONCE;

use super::{
    LOST, RATE, RATE_OF_SEGMENTS, SENT, TAKEN, Taking, copies, part_bytes, rate_of_segments,
};
use crate::cluster_settings::Store;

fn store(settings: &Value) -> Store {
    let store = Store::default();
    store.set_transient(settings.as_object().expect("settings"));
    store
}

#[test]
fn a_node_takes_so_many_copies_at_once() {
    let taking = Taking::default();
    taking.took("a", 0, false);
    taking.took("a", 1, false);
    assert!(!taking.has_room("b", 0, 2));
    assert!(taking.has_room("a", 1, 2), "one it takes goes on");
    assert!(taking.has_room("b", 0, 3));
    taking.took("a", 0, true);
    assert!(taking.has_room("b", 0, 2));
}

#[test]
fn a_copy_without_an_end_is_forgotten() {
    let taking = Taking::default();
    let Some(long_ago) = Instant::now().checked_sub(LOST) else {
        return;
    };
    taking
        .0
        .lock()
        .unwrap()
        .insert(("a".to_owned(), 0), long_ago);
    assert!(taking.has_room("b", 0, 1));
}

#[rstest]
#[case::by_default(json!({}), 8 << 20)]
#[case::a_second(json!({RATE: "2mb"}), 2 << 20)]
#[case::some_way(json!({RATE: "1kb"}), 64 << 10)]
#[case::no_limit(json!({RATE: "-1"}), 8 << 20)]
#[case::none_either(json!({RATE: "0"}), 8 << 20)]
fn a_part_is_what_may_be_sent_in_a_second(#[case] set: Value, #[case] expected: usize) {
    assert_eq!(part_bytes(&store(&set), 8 << 20), expected);
}

#[rstest]
#[case::by_default(json!({}), 2, 2)]
#[case::both(json!({AT_ONCE: "5"}), 5, 5)]
#[case::one_of_them(json!({AT_ONCE: "5", TAKEN: "1"}), 1, 5)]
#[case::the_other(json!({SENT: "0"}), 2, 0)]
fn one_setting_is_the_default_of_two(
    #[case] set: Value,
    #[case] taken: usize,
    #[case] sent: usize,
) {
    let store = store(&set);
    assert_eq!((copies(&store, TAKEN), copies(&store, SENT)), (taken, sent));
}

#[rstest]
#[case::unset(json!({}), None)]
#[case::that_of_recoveries(json!({RATE: "2mb"}), None)]
#[case::shared(json!({RATE_OF_SEGMENTS: "-1b"}), None)]
#[case::its_own(json!({RATE_OF_SEGMENTS: "2mb"}), Some(2 << 20))]
#[case::no_limit(json!({RATE_OF_SEGMENTS: "0"}), Some(0))]
fn segments_may_have_a_rate_of_their_own(#[case] settings: Value, #[case] expected: Option<u64>) {
    assert_eq!(rate_of_segments(&store(&settings)), expected);
}
