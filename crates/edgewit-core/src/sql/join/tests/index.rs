//! What a join asks an index for.

use rstest::rstest;
use serde_json::{Value, json};

use super::{MOST, columns, rows_of};
use crate::{
    mapping::{FieldType, Mappings},
    sql::{
        expression::{Context, Dialect},
        join::{Join, Rows, Schema},
        parser::select_of,
    },
};

fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "k": {"type": "keyword"}, "n": {"type": "byte"}, "f": {"type": "double"}, "t": {"type": "text"},
        "short": {"type": "keyword", "ignore_above": 2}, "off": {"type": "keyword", "index": false},
    }}))
    .unwrap_or_default()
}

/// The query for the documents of the index `i` that joins `t`, whose rows are `left`.
fn asked(join: &str, left: &Value) -> Value {
    asked_of(vec![mappings()], join, left)
}

/// As [`asked`], of several `indices` as one.
fn asked_of(indices: Vec<Mappings>, join: &str, left: &Value) -> Value {
    let table = columns(&[
        ("a", FieldType::Keyword),
        ("m", FieldType::Long),
        ("d", FieldType::Double),
    ]);
    let select = select_of(&format!("SELECT i.k FROM t {join}"));
    let context = Context::new(Dialect::Sql);
    let schemas = vec![
        table,
        Schema::Index(Box::new(mappings()), indices),
        columns(&[("z", FieldType::Long)]),
    ];
    let schemas = schemas.into_iter().take(select.tables.len()).collect();
    let join = match Join::new(&select, schemas, (context, MOST)) {
        Ok(join) => join,
        Err(error) => panic!("{error:?}"),
    };
    let fetch = join
        .matched(Rows::default(), rows_of(left))
        .and_then(|rows| join.fetch(1, &rows));
    match fetch {
        Ok(Some(fetch)) => fetch.body["query"].clone(),
        other => panic!("{other:?}"),
    }
}

/// Every document, where the index is asked for no value.
fn every() -> Value {
    json!({"match_all": {}})
}

#[rstest]
#[case::text("JOIN i ON i.k = t.a", json!({"terms": {"k": ["x", "y"]}}))]
#[case::swapped("JOIN i ON t.a = i.k", json!({"terms": {"k": ["x", "y"]}}))]
#[case::numbers_that_fit("JOIN i ON i.n = t.m", json!({"terms": {"n": [1, 2]}}))]
#[case::left("LEFT JOIN i ON i.k = t.a", json!({"terms": {"k": ["x", "y"]}}))]
#[case::right("RIGHT JOIN i ON i.k = t.a", every())]
#[case::full("FULL JOIN i ON i.k = t.a", every())]
#[case::computed("JOIN i ON upper(i.k) = t.a", every())]
#[case::a_fraction("JOIN i ON i.f = t.d", every())]
#[case::a_fraction_and_whole_numbers("JOIN i ON i.n = t.d", every())]
#[case::analyzed("JOIN i ON i.t = t.a", every())]
#[case::not_indexed("JOIN i ON i.off = t.a", every())]
#[case::no_equality("JOIN i ON i.n < t.m", every())]
fn an_index_is_asked_for_the_values_of_the_tables_before_it(
    #[case] join: &str,
    #[case] expected: Value,
) {
    let left = json!([
        ["y", 2, 1.5],
        ["x", 1, 1.0],
        ["x", 3_000_000_000_i64, 2.0],
        [null, null, null]
    ]);
    assert_eq!(asked(join, &left), expected);
}

/// Documents with a value that the field ignores are not found by it.
#[test]
fn an_index_is_not_asked_for_values_that_it_ignores() {
    let of = |value: &str| {
        asked(
            "JOIN i ON i.short = t.a",
            &json!([["b", 1, 1], [value, 1, 1]]),
        )
    };
    assert_eq!(of("aa"), json!({"terms": {"short": ["aa", "b"]}}));
    assert_eq!(of("aaa"), every());
}

/// Each index of a table has mappings of its own, and one alone may not find a value.
#[rstest]
#[case::another_type(json!({"k": {"type": "text"}, "n": {"type": "long"}}), "k", every())]
#[case::no_such_field(json!({"n": {"type": "long"}}), "k", every())]
#[case::the_same_type(json!({"k": {"type": "keyword"}}), "k", json!({"terms": {"k": ["x"]}}))]
#[case::another_whole_number(json!({"n": {"type": "integer"}}), "n", json!({"terms": {"n": [1]}}))]
fn every_index_of_a_table_must_find_the_values(
    #[case] other: Value,
    #[case] field: &str,
    #[case] expected: Value,
) {
    let other = Mappings::parse(&json!({"properties": other})).unwrap_or_default();
    let of = if field == "k" { "a" } else { "m" };
    let join = format!("JOIN i ON i.{field} = t.{of}");
    let left = json!([["x", 1, 1.0]]);
    assert_eq!(asked_of(vec![mappings(), other], &join, &left), expected);
}

/// A `long` can be what an `integer` of the other index cannot, and a search of both for it is a mistake.
#[test]
fn a_number_that_one_index_cannot_have_is_not_asked_for() {
    let other = json!({"properties": {"n": {"type": "long"}}});
    let other = Mappings::parse(&other).unwrap_or_default();
    let left = json!([["x", 3_000_000_000_i64, 1.0]]);
    let found = asked_of(vec![mappings(), other], "JOIN i ON i.n = t.m", &left);
    assert_eq!(found, every());
}

#[test]
fn an_index_is_asked_for_ten_thousand_values_at_most() {
    let of = |count: i32| {
        let left = (0..count).map(|n| json!([n.to_string(), n, n])).collect();
        asked("JOIN i ON i.k = t.a", &left)
    };
    let terms = of(10_000)["terms"]["k"].as_array().map(Vec::len);
    assert_eq!(terms, Some(10_000));
    assert_eq!(of(10_001), every());
}

#[rstest]
#[case::in_the_on("JOIN i ON i.n > 5", json!({"range": {"n": {"gt": 5}}}))]
#[case::in_the_where("JOIN i WHERE i.n > 5", json!({"range": {"n": {"gt": 5}}}))]
#[case::in_the_on_of_a_left_join("LEFT JOIN i ON i.n > 5", json!({"range": {"n": {"gt": 5}}}))]
#[case::in_the_where_of_a_left_join("LEFT JOIN i WHERE i.n > 5", every())]
#[case::in_the_on_of_a_right_join("RIGHT JOIN i ON i.n > 5", every())]
#[case::in_the_where_of_a_right_join("RIGHT JOIN i WHERE i.n > 5", every())]
#[case::of_both_tables("JOIN i ON i.n > t.m", every())]
#[case::before_a_right_join("JOIN i RIGHT JOIN u ON true WHERE i.n > 5", every())]
fn an_index_is_asked_what_only_it_must_meet(#[case] join: &str, #[case] expected: Value) {
    let left = json!([["x", 1, 1.0]]);
    assert_eq!(asked(join, &left), expected);
}

#[test]
fn an_index_is_asked_for_everything_at_once() {
    let join = "JOIN i ON i.k = t.a AND i.n > 5 AND i.n < 9";
    let clauses = asked(join, &json!([["x", 1, 1.0]])).to_string();
    for part in ["{\"terms\":{\"k\":[\"x\"]}}", "{\"gt\":5}", "{\"lt\":9}"] {
        assert!(clauses.contains(part), "{clauses}");
    }
}

/// The named fields of the documents that meet what the index could not tell.
#[test]
fn the_rows_of_an_index_have_the_fields_that_are_named() {
    let select = select_of("SELECT i.n FROM i JOIN t ON i.k = t.a WHERE upper(i.k) = 'X'");
    let schemas = vec![
        Schema::Index(Box::new(mappings()), vec![mappings()]),
        columns(&[("a", FieldType::Keyword)]),
    ];
    let context = || Context::new(Dialect::Sql);
    let sources = [
        json!({"k": "x", "n": 1, "f": 1.5}),
        json!({"k": "y", "n": 2}),
        json!({"k": "X"}),
    ];

    let rows = Join::new(&select, schemas, (context(), MOST)).and_then(|join| {
        let fetch = join.fetch(0, &Rows::default())?;
        fetch.map_or(Ok(vec![]), |fetch| fetch.rows(&sources, &context()))
    });

    assert_eq!(
        rows.map(|rows| json!(rows)),
        Ok(json!([["x", 1], ["X", null]]))
    );
}
