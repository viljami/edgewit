use rstest::rstest;
use serde_json::{Value, json};

use super::{GROUP, Grouping, Groups, Tally, hits::Hits, part};
use crate::{
    breaker,
    mapping::Mappings,
    sql::{
        SqlError,
        expression::{Context, Dialect},
        filter::filter,
        parser::select_of,
    },
};

pub(super) fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "k": {"type": "keyword"}, "n": {"type": "integer"}, "f": {"type": "double"}, "ts": {"type": "date"},
        "b": {"type": "boolean"}, "t": {"type": "text", "fields": {"raw": {"type": "keyword"}}},
        "w": {"type": "text"},
    }}))
    .unwrap_or_default()
}

pub(super) fn sources() -> [Value; 5] {
    [
        json!({"k": "a", "n": 1, "f": 1.5, "ts": "2024-01-31T10:15:30Z", "b": true}),
        json!({"k": "b", "n": 2, "f": 2.5, "ts": "2024-02-29T23:59:59.123Z", "b": false}),
        json!({"k": "a", "n": 3, "ts": "2023-12-31T00:00:00Z", "b": true}),
        json!({"k": "c", "n": -4, "f": 0.5}),
        json!({"k": "Ab", "n": 5, "f": 9.0, "ts": "1999-07-04T12:00:00Z", "b": false}),
    ]
}

/// The rows of `sql`, its groups counted from the hits.
fn rows(sql: &str) -> Result<Vec<Value>, SqlError> {
    let (select, mappings) = (select_of(sql), mappings());
    let context = Context::new(Dialect::Sql);
    let grouping = Grouping::of_index(&select, &mappings, Dialect::Sql)?;
    let filter = filter(select.filter.as_ref(), &mappings, &context)?;
    let (hits, _) = Hits::new(&grouping, filter, &mappings).unwrap();
    let mut groups = Groups::default();
    hits.add(&grouping, &mut groups, (&sources(), &context))?;
    let rows = grouping.rows(groups, &context)?;
    Ok(rows.into_iter().map(Value::from).collect())
}

/// The answers of OpenSearch 3.10.
#[rstest]
#[case::an_expression("SELECT upper(k), count(*) FROM a GROUP BY upper(k)", json!([["A", 2], ["AB", 1], ["B", 1], ["C", 1]]))]
#[case::nothing_first("SELECT year(ts) y, count(*) FROM a GROUP BY y", json!([[null, 1], [1999, 1], [2023, 1], [2024, 2]]))]
#[case::on_the_group("SELECT year(ts) + 1 FROM a GROUP BY year(ts)", json!([[null], [2000], [2024], [2025]]))]
#[case::on_aggregates("SELECT k, sum(n) / count(*) + 1 FROM a GROUP BY k", json!([["Ab", 6], ["a", 3], ["b", 3], ["c", -3]]))]
#[case::a_field_that_is_no_group("SELECT k, n + 1 FROM a GROUP BY k", json!([["Ab", null], ["a", null], ["b", null], ["c", null]]))]
#[case::a_constant("SELECT 'x' AS a, count(*) FROM a GROUP BY a", json!([["x", 5]]))]
#[case::a_having("SELECT k, count(*) c FROM a GROUP BY k HAVING c + 1 > 2", json!([["a", 2]]))]
#[case::a_having_on_the_group("SELECT upper(k) u FROM a GROUP BY u HAVING u IN ('A', 'C') AND NOT u = 'C'", json!([["A"]]))]
#[case::an_order("SELECT k FROM a GROUP BY k ORDER BY sum(n) DESC LIMIT 2", json!([["Ab"], ["a"]]))]
#[case::an_order_by_two("SELECT year(ts) y, k FROM a GROUP BY year(ts), k ORDER BY y DESC, k", json!([[2024, "a"], [2024, "b"], [2023, "a"], [1999, "Ab"], [null, "c"]]))]
#[case::an_offset("SELECT k FROM a GROUP BY k ORDER BY k LIMIT 2 OFFSET 1", json!([["a"], ["b"]]))]
#[case::distinct("SELECT DISTINCT k AS z, n % 2 AS m FROM a ORDER BY z, m", json!([["Ab", 1], ["a", 1], ["b", 0], ["c", 0]]))]
#[case::distinct_groups("SELECT DISTINCT count(*) FROM a GROUP BY k", json!([[1], [2]]))]
#[case::everything("SELECT DISTINCT * FROM a WHERE n * 1 = 1", json!([[true, null, 1.5, null, "a", 1, "2024-01-31 10:15:30"]]))]
#[case::no_group("SELECT count(*), sum(n), max(n) + 1 FROM a WHERE n + 1 > 100", json!([[0, 0, null]]))]
#[case::no_group_that_is_left("SELECT count(*) FROM a HAVING count(*) > 100", json!([]))]
#[case::groups_of_nothing("SELECT k, count(*) FROM a WHERE n + 1 > 100 GROUP BY k", json!([]))]
#[case::a_part_of_the_rows("SELECT count(*) FILTER(WHERE f + 1 > 2) FROM a", json!([[3]]))]
#[case::the_order_of_one_group("SELECT count(*) FROM a ORDER BY k", json!([[5]]))]
fn groups_have_rows(#[case] sql: &str, #[case] expected: Value) {
    assert_eq!(rows(sql).map(Value::from), Ok(expected));
}

#[rstest]
#[case::a_field(
    "SELECT max(n), n FROM a",
    "Explicit GROUP BY clause is required because expression [n] contains non-aggregated column"
)]
#[case::an_expression(
    "SELECT max(n), upper(k) FROM a",
    "Explicit GROUP BY clause is required because expression [upper(k)] contains non-aggregated column"
)]
#[case::an_unknown_field(
    "SELECT max(n), nope FROM a",
    "can't resolve Symbol(namespace=FIELD_NAME, name=nope) in type env"
)]
#[case::an_unknown_group(
    "SELECT count(*) FROM a GROUP BY nope",
    "can't resolve Symbol(namespace=FIELD_NAME, name=nope) in type env"
)]
#[case::an_aggregate_of_an_aggregate(
    "SELECT max(max(n)) FROM a",
    "can't evaluate on aggregator: max"
)]
#[case::an_aggregate_of_rows(
    "SELECT k FROM a WHERE max(n) > 1 GROUP BY k",
    "can't evaluate on aggregator: max"
)]
fn what_no_group_has_is_refused(#[case] sql: &str, #[case] details: &str) {
    assert_eq!(
        rows(sql).map_err(|error| error.details),
        Err(details.to_owned())
    );
}

#[test]
fn columns_are_named_and_typed() {
    let select = select_of("SELECT upper(k) AS u, max( n ), avg(f) FROM a GROUP BY u");

    let found = Grouping::of_index(&select, &mappings(), Dialect::Sql);

    let shown: Vec<Value> = found
        .map(|grouping| grouping.columns)
        .unwrap_or_default()
        .iter()
        .map(super::Column::schema)
        .collect();
    assert_eq!(
        shown,
        [
            json!({"name": "upper(k)", "alias": "u", "type": "keyword"}),
            json!({"name": "max( n )", "type": "integer"}),
            json!({"name": "avg(f)", "type": "double"}),
        ]
    );
}

/// Each group counts its keys and tallies once, and each value that an aggregate keeps for it.
#[test]
fn groups_tell_what_they_keep() {
    let (select, mappings) = (
        select_of("SELECT k, count(DISTINCT n) FROM a GROUP BY k"),
        mappings(),
    );
    let context = Context::new(Dialect::Sql);
    let grouping = Grouping::of_index(&select, &mappings, Dialect::Sql)
        .unwrap_or_else(|error| panic!("{error:?}"));
    let mut groups = Groups::default();
    let mut add = |k: &str, n: i64| {
        let before = groups.kept.rest;
        let added = grouping.add(&mut groups, &context, &|name| match name {
            "k" => json!(k),
            _ => json!(n),
        });
        assert_eq!(added, Ok(()));
        groups.kept.rest - before
    };

    let value = 48 + 1;
    let group = GROUP + r#"["a"]"#.len() + breaker::size_of(&json!(["a"])) + size_of::<Tally>();
    assert_eq!(add("a", 1), group + value);
    assert_eq!(add("a", 2), value);
    assert_eq!(add("a", 2), 0);
    assert_eq!(add("b", 2), group + value);
}

#[rstest]
#[case::sql(Dialect::Sql, "GROUP BY")]
#[case::ppl(Dialect::Ppl, "stats")]
fn a_refusal_names_the_part_of_the_statement(#[case] dialect: Dialect, #[case] expected: &str) {
    assert_eq!(part(dialect), expected);
}
