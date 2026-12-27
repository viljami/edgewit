use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    mapping::Mappings,
    ppl::{field_not_found, parser::parse, table::Table},
    sql::{SqlError, expression::Expr, parser::Order},
};

/// The answers of OpenSearch 3.10 on these rows, `g` and `c` keywords and `v` a long.
fn table(ordered: bool) -> Table {
    let mappings = Mappings::parse(&json!({"properties": {
        "g": {"type": "keyword"}, "c": {"type": "keyword"}, "v": {"type": "long"},
    }}))
    .unwrap_or_default();
    let rows = [
        json!({"g": "x", "c": "red", "v": 1}),
        json!({"g": "x", "c": "blue", "v": 2}),
        json!({"g": "y", "c": "red", "v": 3}),
        json!({"g": "x", "c": "red", "v": 4}),
        json!({"g": "y", "c": "green", "v": 5}),
        json!({"c": "red", "v": 6}),
        json!({"g": "y", "v": 7}),
        json!({"g": "z", "c": "blue", "v": 8}),
        json!({"g": "x", "c": "red", "v": 9}),
    ];
    let order = Order {
        field: "v".to_owned(),
        expr: Expr::Field("v".to_owned()),
        ascending: true,
        nulls_first: true,
    };
    let order = if ordered { vec![order] } else { Vec::new() };
    Table::of_sources(&mappings, &rows)
        .sorted(&order)
        .unwrap_or_else(|error| panic!("{error:?}"))
}

fn after(query: &str) -> Result<(Vec<String>, Vec<Vec<Value>>), SqlError> {
    let commands = parse(&format!("source=dd | {query}"))
        .unwrap_or_else(|error| panic!("{error:?}"))
        .commands;
    let done = table(false).apply(&commands)?;
    let rows = done.rows();
    Ok((
        done.columns.into_iter().map(|column| column.name).collect(),
        rows,
    ))
}

fn values(query: &str) -> Vec<Value> {
    after(query)
        .unwrap_or_else(|error| panic!("{error:?}"))
        .1
        .into_iter()
        .map(Value::from)
        .collect()
}

#[rstest]
#[case::first_of_each_value_by_value("dedup g | fields g, v", json!([["x", 1], ["y", 3], ["z", 8]]))]
#[case::two_of_each("dedup 2 g | fields v", json!([[1], [2], [3], [5], [8]]))]
#[case::by_two_fields("dedup g, c | fields v", json!([[2], [1], [5], [3], [8]]))]
#[case::keeping_empty_first("dedup g keepempty=true | fields v", json!([[6], [1], [3], [8]]))]
#[case::in_the_order_asked("sort - v | dedup g | fields g, v", json!([["x", 9], ["z", 8], ["y", 7]]))]
#[case::consecutive(
    "dedup g consecutive=true | fields v",
    json!([[1], [3], [4], [5], [8], [9]])
)]
fn dedup_keeps_the_first_rows(#[case] query: &str, #[case] expected: Value) {
    assert_eq!(Value::from(values(query)), expected);
}

#[rstest]
#[case::most_common_first_ties_by_value_nulls_last(
    "top c",
    json!([["red", 5], ["blue", 2], ["green", 1], [null, 1]])
)]
#[case::the_first_two("top 2 c", json!([["red", 5], ["blue", 2]]))]
#[case::per_group_groups_nulls_first(
    "top 1 c by g",
    json!([[null, "red", 1], ["x", "red", 3], ["y", "green", 1], ["z", "blue", 1]])
)]
#[case::least_common_first("rare c", json!([["green", 1], [null, 1], ["blue", 2], ["red", 5]]))]
#[case::counts_filter_after("top c | where count > 2", json!([["red", 5]]))]
#[case::none("top 0 c", json!([]))]
fn top_and_rare_count_values(#[case] query: &str, #[case] expected: Value) {
    assert_eq!(Value::from(values(query)), expected);
}

#[test]
fn top_shows_the_groups_the_fields_and_the_count() {
    let found = after("top c by g").map(|(names, _)| names);

    assert_eq!(found, Ok(vec!["g".into(), "c".into(), "count".into()]));
}

#[test]
fn eval_adds_columns_last_and_reads_earlier_ones() {
    let found = after("eval w = v * 2, u = upper(g), x = w + 1 | where x > 15 | fields u, x");

    assert_eq!(
        found,
        Ok((
            vec!["u".into(), "x".into()],
            vec![vec![json!("Z"), json!(17)], vec![json!("X"), json!(19)]]
        ))
    );
}

#[test]
fn a_field_that_eval_replaces_comes_last() {
    let found = after("eval v = v * 10 | head 1").map(|(names, rows)| (names, rows[0].clone()));

    assert_eq!(
        found,
        Ok((
            vec!["c".into(), "g".into(), "v".into()],
            vec![json!("red"), json!("x"), json!(10)]
        ))
    );
}

#[rstest]
#[case::eval("eval w = nope + 1")]
#[case::dedup("dedup nope")]
#[case::top("top nope")]
#[case::top_by("top c by nope")]
fn an_unknown_field_is_not_found(#[case] query: &str) {
    assert_eq!(after(query), Err(field_not_found("nope")));
}

#[test]
fn stats_after_other_commands_are_of_the_rows() {
    assert_eq!(
        values("head 5 | stats count() as n, sum(v), first(c) by g"),
        [json!([3, 7, "red", "x"]), json!([2, 8, "red", "y"]),]
    );
    // As in OpenSearch, a sum of no rows is `NULL` here, and 0 where the search counts.
    assert_eq!(
        values("head 5 | where v > 9 | stats count(), sum(v)"),
        [json!([0, null])]
    );
    assert_eq!(after("fields g | stats sum(v)"), Err(field_not_found("v")));
}
