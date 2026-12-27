use rstest::rstest;

use crate::{ppl, sql::parser::select_of};

#[rstest]
#[case::compared("n > 1 AND k = 'a'", r#"and(>(n, 1), =(k, "a"))"#)]
#[case::either("n >= 1 OR NOT k <> 'a'", r#"or(>=(n, 1), not(!=(k, "a")))"#)]
#[case::arithmetic("-n + 2 * n = 1.5", "=(+(-(n), *(2, n)), 1.5)")]
#[case::among("k IN ('a', 'b')", r#"in(k, ["a", "b"])"#)]
#[case::between("n BETWEEN 1 AND 3", "between(n, 1, 3)")]
#[case::like("k LIKE 'a%'", r#"like(k, "a%")"#)]
#[case::regexp("k REGEXP 'a+'", r#"regexp(k, "a+")"#)]
#[case::null("k IS NULL", "is null(k)")]
#[case::called("abs(n) = 1", "=(abs(n), 1)")]
#[case::cast("CAST(n AS string) = '1'", r#"=(cast_to_string(n), "1")"#)]
#[case::interval("d > now() - INTERVAL 1 DAY", ">(d, -(now(), interval(1, day)))")]
#[case::case(
    "CASE WHEN n > 1 THEN 'x' ELSE 'y' END = 'x'",
    r#"=(case when >(n, 1) then "x" else "y" end, "x")"#
)]
#[case::case_of(
    "CASE n WHEN 1 THEN 'x' WHEN 2 THEN 'z' END = 'x'",
    r#"=(case n when 1 then "x" when 2 then "z" end, "x")"#
)]
#[case::full_text("match(t, 'a', slop=1)", r#"match(t, "a", slop="1")"#)]
#[case::full_text_of_several("multi_match([t^2, u], 'a')", r#"multi_match([t^2, u], "a")"#)]
#[case::weighted("score(match(t, 'a'), 2)", r#"score(match(t, "a"), 2)"#)]
#[case::highlighted(
    "highlight(t, pre_tags='<b>') = 1",
    r#"=(highlight(t, pre_tags="<b>"), 1)"#
)]
#[case::among_rows("n IN (SELECT n FROM a)", "in(n, subquery())")]
#[case::exists("EXISTS (SELECT n FROM a)", "exists(subquery())")]
#[case::one_value("n = (SELECT max(n) FROM a)", "=(n, subquery())")]
fn a_condition_is_written_as_calls(#[case] condition: &str, #[case] shown: &str) {
    let select = select_of(&format!("SELECT * FROM a WHERE {condition}"));

    assert_eq!(
        select.filter.map(|filter| filter.to_string()),
        Some(shown.to_owned())
    );
}

#[rstest]
#[case::all("count(*) > 1", ">(count(*), 1)")]
#[case::once_each("count(DISTINCT n) > 1", ">(count(distinct n), 1)")]
#[case::some(
    "count(*) FILTER(WHERE n > 2) > 1",
    ">(count(*) filter(where >(n, 2)), 1)"
)]
fn an_aggregate_is_written_as_in_the_statement(#[case] having: &str, #[case] shown: &str) {
    let select = select_of(&format!("SELECT k FROM a GROUP BY k HAVING {having}"));

    assert_eq!(
        select.having.map(|having| having.to_string()),
        Some(shown.to_owned())
    );
}

#[rstest]
#[case::numbers("span(n, 2)", "span(n, 2)")]
#[case::months("span(d, 3M)", "span(d, 3 month)")]
#[case::weeks("span(d, 1w)", "span(d, 1 week)")]
fn a_span_shows_its_size(#[case] key: &str, #[case] shown: &str) {
    let query = ppl::parser::parse(&format!("source=a | stats count() by {key}"))
        .unwrap_or_else(|error| panic!("{error:?}"));
    let plan = ppl::plan::plan(&query).unwrap_or_else(|error| panic!("{error:?}"));

    let shown_keys: Vec<String> = plan.select.group.iter().map(ToString::to_string).collect();
    assert_eq!(shown_keys, [shown]);
}

#[rstest]
#[case("microsecond")]
#[case("second")]
#[case("minute")]
#[case("hour")]
#[case("week")]
#[case("month")]
#[case("quarter")]
#[case("year")]
fn an_interval_shows_its_unit(#[case] unit: &str) {
    let select = select_of(&format!(
        "SELECT * FROM a WHERE d > now() - INTERVAL 2 {unit}"
    ));

    assert_eq!(
        select.filter.map(|filter| filter.to_string()),
        Some(format!(">(d, -(now(), interval(2, {unit})))"))
    );
}

#[rstest]
#[case::either("n = 1 xor k = 'a'", r#"xor(=(n, 1), =(k, "a"))"#)]
fn ppl_has_a_join_of_its_own(#[case] condition: &str, #[case] shown: &str) {
    let query = ppl::parser::parse(&format!("source=a | where {condition}"))
        .unwrap_or_else(|error| panic!("{error:?}"));
    let plan = ppl::plan::plan(&query).unwrap_or_else(|error| panic!("{error:?}"));

    assert_eq!(
        plan.select.filter.map(|filter| filter.to_string()),
        Some(shown.to_owned())
    );
}
