use std::sync::Arc;

use rstest::rstest;
use serde_json::json;

use super::{Condition, next_name, parse, run};
use crate::{
    catalog::Catalog,
    engine::{Engine, index_from},
    error::ErrorKind,
    shard::Change,
};

#[rstest]
#[case::padded("logs-000001", "logs-000002")]
#[case::short("logs-9", "logs-000010")]
#[case::long("logs-1234567", "logs-1234568")]
#[case::dashes("a-b-000041", "a-b-000042")]
fn rollover_names_count_up(#[case] old: &str, #[case] next: &str) {
    assert_eq!(next_name(old).unwrap(), next);
}

#[rstest]
#[case::no_dash("logs")]
#[case::no_number("logs-")]
#[case::letters("logs-1a")]
fn rollover_needs_a_trailing_number(#[case] old: &str) {
    let err = next_name(old).unwrap_err();
    assert_eq!(
        err.reason,
        format!("index name [{old}] does not match pattern '^.*-\\d+$'")
    );
}

#[test]
fn conditions_parse_with_their_labels() {
    let request =
        parse(br#"{"conditions":{"max_age":"7d","max_docs":10,"max_size":"1GB"}}"#).unwrap();
    let labels: Vec<String> = request.conditions.iter().map(Condition::label).collect();
    assert_eq!(
        labels,
        ["[max_age: 7d]", "[max_docs: 10]", "[max_size: 1gb]"]
    );
}

#[test]
fn unknown_conditions_are_refused() {
    let err = parse(br#"{"conditions":{"min_docs":1}}"#).unwrap_err();
    assert_eq!(err.kind, ErrorKind::XContentParseException);
    assert_eq!(
        err.reason,
        "[1:27] [rollover] failed to parse field [conditions]"
    );
}

/// A condition is met from the very value on that it names: the index has four documents in two shards.
#[test]
fn an_index_is_held_against_each_condition() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    let body = json!({"settings": {"number_of_shards": 2}, "aliases": {"logs": {}}});
    let meta = index_from("logs-1", body.to_string().as_bytes()).unwrap();
    engine.catalog().create(meta).unwrap();
    for id in ["1", "2", "3", "4"] {
        let (_, shard) = engine.index_for("logs-1", id).unwrap();
        let source = json!({"text": id.repeat(100)}).to_string();
        shard.write(id, |_| Ok(Change::Index(source))).unwrap();
    }
    engine.refresh("logs-1").unwrap();
    let stats = engine.stats_of("logs-1").unwrap();
    let (all, largest) = (stats.bytes(), stats.largest_shard().1);
    assert!(0 < largest && largest < all, "{largest} of {all}");
    let created = i64::try_from(stats.created).unwrap();
    let is_met = |name: &str, value: &str| {
        let request = parse(json!({"conditions": {name: value}}).to_string().as_bytes()).unwrap();
        let outcome = run(&engine, "logs", None, &request, true, created + 5000).unwrap();
        outcome.conditions[0].1
    };
    for (name, met, unmet) in [
        ("max_age", "5s".to_owned(), "6s".to_owned()),
        ("max_docs", "4".to_owned(), "5".to_owned()),
        ("max_size", format!("{all}b"), format!("{}b", all + 1)),
        (
            "max_primary_shard_size",
            format!("{largest}b"),
            format!("{}b", largest + 1),
        ),
    ] {
        assert!(is_met(name, &met), "{name} {met}");
        assert!(!is_met(name, &unmet), "{name} {unmet}");
    }
}
