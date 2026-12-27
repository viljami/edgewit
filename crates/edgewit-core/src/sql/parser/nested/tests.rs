use rstest::rstest;

use super::DEEPEST;
use crate::sql::{
    SqlError,
    parser::{Column, Columns, Source, parse, select_of},
};

#[rstest]
#[case::nothing_in_it("SELECT * FROM (SELECT) t", SqlError::parser(")", 22))]
#[case::ends_early("SELECT * FROM (SELECT a FROM ex WHERE) t", SqlError::parser(")", 38))]
#[case::left_open("SELECT * FROM (SELECT a FROM ex", SqlError::eof())]
#[case::too_much(
    "SELECT * FROM (SELECT a FROM ex LIMIT 1 a) t",
    SqlError::parser("a", 41)
)]
#[case::no_place_for_one(
    "SELECT a FROM ex ORDER BY upper(SELECT 1)",
    SqlError::parser("SELECT", 38)
)]
#[case::an_expression_after_it(
    "SELECT a FROM ex WHERE a IN (SELECT 1, 2 b c)",
    SqlError::parser("c", 44)
)]
#[case::more_beside_it("SELECT a FROM ex WHERE a = ((SELECT 1) 2)", SqlError::parser("2", 40))]
fn a_mistake_in_parentheses_is_named(#[case] sql: &str, #[case] expected: SqlError) {
    assert_eq!(parse(sql), Err(expected));
}

#[test]
fn parentheses_in_parentheses_close_in_turn() {
    let select = select_of(
        "SELECT * FROM (SELECT max(n) AS m FROM ex WHERE (n + (1)) > 1 GROUP BY k) t LIMIT 3",
    );

    let Source::Select(inner) = &select.tables[0].source else {
        panic!("no SELECT: {select:?}");
    };
    assert_eq!((inner.group.len(), inner.limit), (1, None));
    assert_eq!(select.limit, Some(3));
}

#[rstest]
#[case::as_deep_as_may_be(DEEPEST, true)]
#[case::too_deep(DEEPEST + 1, false)]
fn selects_nest_so_deep(#[case] depth: usize, #[case] works: bool) {
    let sql = format!(
        "{}SELECT a FROM ex{}",
        "SELECT a FROM (".repeat(depth),
        ")".repeat(depth)
    );

    assert_eq!(parse(&sql).is_ok(), works);
}

/// A column is named as written, without what stands after its statement.
#[test]
fn the_last_column_ends_with_its_parentheses() {
    let select = select_of("SELECT * FROM (SELECT 1, 2 + 3 ) AS t");

    let Source::Select(inner) = &select.tables[0].source else {
        panic!("no SELECT: {select:?}");
    };
    let Columns::Named(columns) = &inner.columns else {
        panic!("no columns: {inner:?}");
    };
    let names: Vec<&str> = columns.iter().map(Column::name).collect();
    assert_eq!(names, ["1", "2 + 3"]);
}
