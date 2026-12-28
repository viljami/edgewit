use rstest::rstest;
use serde_json::{Value, json};

use super::{field_columns, fields, like, table_columns, tables};
use crate::mapping::Mappings;

fn mappings(properties: &Value) -> Mappings {
    Mappings::parse(&json!({ "properties": properties })).unwrap_or_default()
}

#[test]
fn tables_are_listed_in_name_order() {
    let rows = tables("test-cluster", vec!["b".to_owned(), ".a".to_owned()]);

    assert_eq!(table_columns().len(), 10);
    assert_eq!(
        rows.iter().map(|row| row[..4].to_vec()).collect::<Vec<_>>(),
        vec![
            vec![
                json!("test-cluster"),
                Value::Null,
                json!(".a"),
                json!("BASE TABLE")
            ],
            vec![
                json!("test-cluster"),
                Value::Null,
                json!("b"),
                json!("BASE TABLE")
            ],
        ]
    );
}

#[test]
fn fields_are_numbered_per_index_in_hash_order_with_objects_and_without_multi_fields() {
    let indices = vec![
        ("z".to_owned(), mappings(&json!({"n": {"type": "long"}}))),
        (
            "a".to_owned(),
            mappings(&json!({
                "t": {"type": "text", "fields": {"raw": {"type": "keyword"}}},
                "o": {"properties": {"x": {"type": "keyword"}}},
                "ts": {"type": "date"},
            })),
        ),
    ];

    let rows = fields("test-cluster", &indices, None);

    assert_eq!(field_columns().len(), 24);
    assert_eq!(
        rows.iter()
            .map(|row| (
                row[2].clone(),
                row[3].clone(),
                row[5].clone(),
                row[16].clone()
            ))
            .collect::<Vec<_>>(),
        vec![
            (json!("a"), json!("t"), json!("text"), json!(1)),
            (json!("a"), json!("o.x"), json!("keyword"), json!(2)),
            (json!("a"), json!("o"), json!("object"), json!(3)),
            (json!("a"), json!("ts"), json!("date"), json!(4)),
            (json!("z"), json!("n"), json!("long"), json!(1)),
        ]
    );
}

#[test]
fn a_columns_pattern_renumbers_the_fields_it_keeps() {
    let indices = vec![(
        "a".to_owned(),
        mappings(
            &json!({"k": {"type": "keyword"}, "o": {"properties": {"x": {"type": "keyword"}}}}),
        ),
    )];

    let rows = fields("test-cluster", &indices, Some("o%"));

    assert_eq!(
        rows.iter()
            .map(|row| (row[3].clone(), row[16].clone()))
            .collect::<Vec<_>>(),
        vec![(json!("o.x"), json!(1)), (json!("o"), json!(2))]
    );
}

#[rstest]
#[case::any("logs-2024", "logs%", true)]
#[case::star("logs-2024", "logs-*", true)]
#[case::one("ab", "a_", true)]
#[case::one_too_few("a", "a_", false)]
#[case::exact("ab", "abc", false)]
#[case::another_letter_case("AB", "a%", false)]
#[case::runs("a-b-c", "%-%c", true)]
fn like_reads_percent_underscore_and_star(
    #[case] text: &str,
    #[case] pattern: &str,
    #[case] matched: bool,
) {
    assert_eq!(like(text, pattern), matched);
}

/// Each run used to try every rest of the name again for the runs after it.
#[test]
fn many_runs_take_no_longer_than_one() {
    let name = "a".repeat(200);
    let pattern = format!("{}b", "a%".repeat(50));
    let started = std::time::Instant::now();
    assert!(!like(&name, &pattern));
    assert!(started.elapsed().as_secs() < 5);
}

#[test]
fn a_described_index_has_the_names_that_ppl_gives_types() {
    let mappings = mappings(&json!({"a": {"type": "keyword"}, "n": {"type": "long"}}));
    let rows = super::described("test-cluster", "i*", &mappings);
    let mut shown: Vec<_> = rows
        .iter()
        .map(|row| (row[2].clone(), row[3].clone(), row[5].clone()))
        .collect();
    shown.sort_by_key(|(_, name, _)| name.to_string());
    assert_eq!(
        shown,
        [
            (json!("i*"), json!("a"), json!("string")),
            (json!("i*"), json!("n"), json!("bigint"))
        ]
    );
    let places: Vec<_> = rows.iter().map(|row| row[16].clone()).collect();
    assert_eq!(places, [json!(0), json!(1)]);
}
