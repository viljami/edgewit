use serde_json::{Value, json};

use super::Table;
use crate::{
    mapping::{FieldType, Mappings},
    ppl::{field_not_found, parser::parse},
    sql::rows::Column,
};

fn table() -> Table {
    let mappings = Mappings::parse(&json!({"properties": {
        "k": {"type": "keyword"}, "n": {"type": "long"}, "ts": {"type": "date"},
        "o": {"properties": {"x": {"type": "keyword"}}},
    }}))
    .unwrap_or_default();
    Table::of_sources(
        &mappings,
        &[
            json!({"k": "a", "n": 5, "ts": "2024-01-02T03:04:05.120Z", "o": {"x": "p"}}),
            json!({"k": "b", "n": 7}),
            json!({"k": "c"}),
        ],
    )
}

fn after(query: &str) -> Result<(Vec<String>, Vec<Vec<Value>>), crate::sql::SqlError> {
    let commands = parse(&format!("source=a | {query}"))
        .unwrap_or_else(|error| panic!("{error:?}"))
        .commands;
    let done = table().apply(&commands)?;
    let rows = done.rows();
    Ok((
        done.columns.into_iter().map(|column| column.name).collect(),
        rows,
    ))
}

#[test]
fn the_source_shows_top_level_fields() {
    let found = table();

    assert_eq!(
        found
            .columns
            .iter()
            .map(|column| column.name.as_str())
            .collect::<Vec<_>>(),
        ["k", "n", "o", "ts"]
    );
    assert_eq!(
        found.rows()[0],
        [
            json!("a"),
            json!(5),
            json!({"x": "p"}),
            json!("2024-01-02 03:04:05.12")
        ]
    );
}

#[test]
fn commands_pick_filter_order_and_rename() {
    let found = after("fields k, o.x, n | where n > 4 | sort - n | rename o.x as x | head 1");

    assert_eq!(
        found,
        Ok((
            vec!["k".into(), "x".into(), "n".into()],
            vec![vec![json!("b"), Value::Null, json!(7)]]
        ))
    );
}

#[test]
fn dropping_an_object_keeps_its_fields_in_its_place() {
    let found = after("fields - o, ts");

    assert_eq!(
        found.map(|(names, _)| names),
        Ok(vec!["k".into(), "n".into(), "o.x".into()])
    );
}

#[test]
fn a_field_dropped_earlier_is_not_found() {
    assert_eq!(after("fields k | where n > 0"), Err(field_not_found("n")));
}

#[test]
fn groups_show_under_their_aliases() {
    let groups = Table::of_groups(
        vec![
            Column {
                alias: Some("c".into()),
                ..Column::plain("count()", FieldType::Long)
            },
            Column::plain("k", FieldType::Keyword),
        ],
        vec![vec![json!(2), json!("a")], vec![json!(1), json!("b")]],
    );

    let sorted = groups.apply(
        &parse("source=a | sort c")
            .map(|query| query.commands)
            .unwrap_or_default(),
    );

    assert_eq!(
        sorted.map(|table| table.rows()),
        Ok(vec![vec![json!(1), json!("b")], vec![json!(2), json!("a")]])
    );
}

#[test]
fn a_name_that_is_taken_gets_a_number() {
    let found = after("stats count() by k, k, k | head 1");

    assert_eq!(
        found,
        Ok((
            vec!["count()".into(), "k".into(), "k0".into(), "k1".into()],
            vec![vec![json!(1), json!("a"), json!("a"), json!("a")]]
        ))
    );
}
