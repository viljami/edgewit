use rstest::rstest;

use crate::sql::parser::{parse, select_of};

const MISPLACED: &str = "A window function can only be in the columns and the ORDER BY of a SELECT";

#[rstest]
#[case::condition("SELECT id FROM t WHERE RANK() OVER (ORDER BY id) > 1", MISPLACED)]
#[case::group("SELECT count(*) FROM t GROUP BY RANK() OVER (ORDER BY id)", MISPLACED)]
#[case::groups_condition(
    "SELECT k FROM t GROUP BY k HAVING RANK() OVER (ORDER BY k) > 1",
    MISPLACED
)]
#[case::join(
    "SELECT a.k FROM t a JOIN t b ON a.k = RANK() OVER (ORDER BY b.k)",
    MISPLACED
)]
#[case::window_of_a_window("SELECT SUM(RANK() OVER (ORDER BY k)) OVER () FROM t", MISPLACED)]
#[case::window_in_the_order("SELECT RANK() OVER (ORDER BY RANK() OVER ()) FROM t", MISPLACED)]
#[case::no_rows("SELECT 1, RANK() OVER ()", "A window function needs a FROM")]
fn a_window_that_has_no_rows_is_refused(#[case] sql: &str, #[case] expected: &str) {
    let refused = parse(sql).expect_err(sql);

    assert_eq!(refused.details, expected);
}

#[rstest]
#[case::name("SELECT RANK() OVER w FROM t")]
#[case::no_by("SELECT RANK() OVER (PARTITION k) FROM t")]
#[case::order_first("SELECT RANK() OVER (ORDER BY k PARTITION BY g) FROM t")]
#[case::order_without_by("SELECT RANK() OVER (ORDER k) FROM t")]
#[case::frame("SELECT SUM(n) OVER (ORDER BY k ROWS UNBOUNDED PRECEDING) FROM t")]
#[case::nulls("SELECT RANK() OVER (ORDER BY k NULLS k) FROM t")]
#[case::ordinary_function("SELECT ABS(n) OVER (ORDER BY k) FROM t")]
fn what_is_no_window_does_not_parse(#[case] sql: &str) {
    let refused = parse(sql).expect_err(sql);

    assert_eq!(refused.kind, "ParserException", "{refused:?}");
}

#[test]
fn a_statement_without_a_window_stays_as_it_is() {
    let select = select_of("SELECT k, rank FROM t ORDER BY k");

    assert_eq!(select.index, "t");
    assert!(select.tables.is_empty());
}

#[rstest]
#[case::outside("SELECT *, k FROM (SELECT k, n FROM t) AS a")]
#[case::inside("SELECT k FROM (SELECT *, n FROM t) AS a")]
fn columns_beside_all_of_them_wait_for_the_rows(#[case] sql: &str) {
    let select = select_of(sql);

    assert_eq!((select.index.as_str(), select.tables.len()), ("", 1));
}

#[rstest]
#[case::row_number("row_number() over (order by k)", "row_number() over()")]
#[case::rank("RANK() OVER (ORDER BY k)", "rank() over()")]
#[case::dense_rank("DENSE_RANK() OVER (PARTITION BY k)", "dense_rank() over()")]
#[case::aggregate("SUM(n) OVER ()", "sum(n) over()")]
fn a_window_is_shown_in_short(#[case] window: &str, #[case] expected: &str) {
    let select = select_of(&format!("SELECT {window} FROM t"));

    assert_eq!(select.columns.named()[0].item.expr().to_string(), expected);
}

#[test]
fn a_rank_without_over_is_a_call() {
    let select = select_of("SELECT RANK() FROM t");

    assert_eq!(select.columns.named()[0].item.expr().to_string(), "rank()");
}
