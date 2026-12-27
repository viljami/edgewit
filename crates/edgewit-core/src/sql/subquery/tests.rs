use rstest::rstest;
use serde_json::{Value, json};

use super::{MOST, answered, asked};
use crate::{
    mapping::FieldType,
    sql::{
        expression::Expr,
        kind::Kind,
        parser::{Select, select_of},
        rows::Column,
    },
};

/// The one subquery of `SELECT * FROM a WHERE {condition}`.
fn part(condition: &str) -> Expr {
    let select = select_of(&format!("SELECT * FROM a WHERE {condition}"));
    match select.subqueries().as_slice() {
        [part] => (*part).clone(),
        other => panic!("{condition}: {other:?}"),
    }
}

fn long() -> Kind {
    FieldType::Long.into()
}

/// `condition` with its subquery as the constants that `rows` of columns of `kinds` are, or the error's details.
fn constant(condition: &str, kinds: &[Kind], rows: Value) -> Result<Expr, String> {
    let columns: Vec<Column> = kinds
        .iter()
        .map(|kind| Column::plain("x", kind.clone()))
        .collect();
    let rows = serde_json::from_value(rows).unwrap_or_default();
    answered(&part(condition), &columns, rows).map_err(|error| error.details)
}

/// `condition` as it reads where it has no subquery.
fn plain(condition: &str) -> Expr {
    let select = select_of(&format!("SELECT * FROM a WHERE {condition}"));
    select.filter.unwrap_or(Expr::Literal(Value::Null))
}

#[rstest]
#[case::values("n IN (SELECT m FROM b)", json!([[2], [1], [2], [null]]), "n IN (1, 2)")]
#[case::not_even_one("n IN (SELECT m FROM b)", json!([]), "n IN ()")]
#[case::a_row_exists("EXISTS (SELECT m FROM b)", json!([[null]]), "true")]
#[case::no_row_exists("EXISTS (SELECT m FROM b)", json!([]), "false")]
#[case::a_value("n = (SELECT m FROM b)", json!([[7]]), "cast(7 AS long)")]
fn a_subquery_becomes_constants(#[case] condition: &str, #[case] rows: Value, #[case] same: &str) {
    assert_eq!(constant(condition, &[long()], rows), Ok(plain(same)));
}

#[test]
fn no_row_is_null() {
    let null = Ok(Expr::Literal(Value::Null));
    let condition = "n = (SELECT m FROM b)";
    assert_eq!(constant(condition, &[long()], json!([])), null);
    assert_eq!(constant(condition, &[long()], json!([[null]])), null);
}

/// A constant alone would read as an integer or a text.
#[rstest]
#[case::time(Kind::TIMESTAMP, json!("2024-01-31 10:15:30"), "cast('2024-01-31 10:15:30' AS timestamp)")]
#[case::day(Kind::Date, json!("2024-01-31"), "cast('2024-01-31' AS date)")]
#[case::fraction(FieldType::Double.into(), json!(1.5), "cast(1.5 AS double)")]
#[case::text(FieldType::Keyword.into(), json!("a"), "'a'")]
#[case::integer(FieldType::Integer.into(), json!(1), "1")]
fn a_value_keeps_its_type(#[case] kind: Kind, #[case] value: Value, #[case] same: &str) {
    let found = constant("n = (SELECT m FROM b)", &[kind], json!([[value]]));
    assert_eq!(found, Ok(plain(same)));
}

#[rstest]
#[case::two_rows(
    "n = (SELECT m FROM b)", 1, json!([[1], [2]]),
    "A subquery that is compared or shown must have at most one row"
)]
#[case::two_columns("n = (SELECT m, k FROM b)", 2, json!([[1, 2]]), "A subquery in an expression must have one column, but has 2")]
#[case::two_columns_of_an_in("n IN (SELECT m, k FROM b)", 2, json!([[1, 2]]), "A subquery in an expression must have one column, but has 2")]
fn more_than_a_subquery_can_stand_for_is_refused(
    #[case] condition: &str,
    #[case] columns: usize,
    #[case] rows: Value,
    #[case] details: &str,
) {
    let found = constant(condition, &vec![long(); columns], rows);
    assert_eq!(found, Err(details.to_owned()));
}

#[test]
fn an_in_takes_as_many_values_as_a_search() {
    let of = |count: usize| {
        let rows = (0..count).map(|n| json!([n])).collect();
        constant("n IN (SELECT m FROM b)", &[long()], rows).map(|_| ())
    };
    assert_eq!(of(MOST), Ok(()));
    let refused = "An IN takes at most 65536 values, but its subquery has 65537. A JOIN takes more";
    assert_eq!(of(MOST + 1), Err(refused.to_owned()));
}

/// The rows that tell the answer are few.
#[rstest]
#[case::a_value("n = (SELECT m FROM b)", "SELECT m FROM b LIMIT 2")]
#[case::a_value_of_one_row("n = (SELECT m FROM b LIMIT 1)", "SELECT m FROM b LIMIT 1")]
#[case::whether_one_exists("EXISTS (SELECT * FROM b)", "SELECT * FROM b LIMIT 1")]
#[case::values("n IN (SELECT m FROM b ORDER BY m)", "SELECT DISTINCT m FROM b")]
#[case::the_first_values(
    "n IN (SELECT m FROM b ORDER BY m LIMIT 3)",
    "SELECT m FROM b ORDER BY m LIMIT 3"
)]
#[case::values_after_the_first(
    "n IN (SELECT m FROM b ORDER BY m LIMIT 9 OFFSET 3)",
    "SELECT m FROM b ORDER BY m LIMIT 9 OFFSET 3"
)]
#[case::groups(
    "n IN (SELECT max(m) FROM b GROUP BY k)",
    "SELECT max(m) FROM b GROUP BY k"
)]
#[case::a_constant("n IN (SELECT 1)", "SELECT 1")]
fn a_subquery_reads_no_more_than_it_needs(#[case] condition: &str, #[case] expected: &str) {
    assert_eq!(asked(&part(condition)), Some(select_of(expected)));
}

#[test]
fn only_a_subquery_is_asked() {
    assert_eq!(asked(&Expr::Literal(json!(1))), None::<Select>);
}
