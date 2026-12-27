use rstest::rstest;
use serde_json::{Value, json};

use super::{Kind, all, is_prefix, validation};
use crate::{node::Node, search::pool};

#[rstest]
#[case::flag(Kind::Bool, json!({"type": "boolean"}))]
#[case::off(Kind::Off, json!({"type": "boolean"}))]
#[case::any_number(Kind::Int(i32::MIN), json!({"type": "integer"}))]
#[case::least(Kind::Int(-1), json!({"type": "integer", "min": "-1"}))]
#[case::between(Kind::Between(1, 168), json!({"type": "integer", "min": "1", "max": "168"}))]
#[case::fraction(Kind::Double(1.0), json!({"type": "double", "min": "1.0"}))]
#[case::length(Kind::Length, json!({"type": "time", "min": "0ms"}))]
#[case::memory(Kind::Memory, json!({"type": "memory_size", "min": "0%", "max": "100%"}))]
#[case::words(Kind::OneOf(&["all"]), Value::Null)]
#[case::text(Kind::Text, Value::Null)]
fn the_values_that_a_setting_takes_are_told(#[case] kind: Kind, #[case] expected: Value) {
    assert_eq!(validation(kind).unwrap_or_default(), expected);
}

#[rstest]
#[case("search.*", true)]
#[case("a-b.c_d.*", true)]
#[case("*", false)]
#[case(".*", false)]
#[case("a..*", false)]
#[case("a.*.*", false)]
#[case("a b.*", false)]
fn a_prefix_is_whole_words(#[case] name: &str, #[case] expected: bool) {
    assert_eq!(is_prefix(name), expected);
}

#[test]
fn what_is_read_when_the_node_starts_is_not_dynamic() {
    let all = all(&Node::default());

    let fixed = all.iter().filter(|(_, told)| told["dynamic"] == false);
    let fixed: Vec<&str> = fixed.map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        fixed,
        ["indexing_pressure.memory.limit", "thread_pool.search.size"]
    );
}

/// The node knows the length of its queue, whatever the table says.
#[test]
fn a_default_is_that_of_the_table_or_of_the_node() {
    let all = all(&Node::default());

    assert_eq!(all["search.max_buckets"]["default"], "65535");
    let queue = &all["thread_pool.search.queue_size"]["default"];
    assert_eq!(*queue, pool::node().configured().1.to_string());
}
