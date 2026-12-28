use rstest::rstest;

use crate::sql::{
    SqlError,
    parser::{How, Source, Table, parse, select_of},
};

/// The tables of `sql`, each as its source, its name, what it is shown as and how it joins, with `ON` where it has one.
fn tables(sql: &str) -> Vec<String> {
    let shown = |table: &Table| {
        let source = match &table.source {
            Source::Index(index) => index.clone(),
            Source::Select(select) => format!("({})", select.index),
        };
        let on = if table.on.is_some() { " on" } else { "" };
        let Table {
            name, shown, how, ..
        } = table;
        format!("{source} {name} {shown} {how:?}{on}")
    };
    select_of(sql).tables.iter().map(shown).collect()
}

#[rstest]
#[case::plain("FROM a x JOIN b y ON x.i = y.i", &["a x x Inner", "b y y Inner on"])]
#[case::inner("FROM a AS x inner join b AS y ON x.i = y.i", &["a x x Inner", "b y y Inner on"])]
#[case::no_aliases("FROM a JOIN b ON a.i = b.i", &["a a a_0 Inner", "b b b_1 Inner on"])]
#[case::left("FROM a LEFT JOIN b ON a.i = b.i", &["a a a_0 Inner", "b b b_1 Left on"])]
#[case::left_outer("FROM a x LEFT OUTER JOIN b ON x.i = b.i", &["a x x Inner", "b b b_1 Left on"])]
#[case::right("FROM a RIGHT JOIN b ON a.i = b.i", &["a a a_0 Inner", "b b b_1 Right on"])]
#[case::right_outer("FROM a RIGHT OUTER JOIN b ON a.i = b.i", &["a a a_0 Inner", "b b b_1 Right on"])]
#[case::full("FROM a FULL JOIN b ON a.i = b.i", &["a a a_0 Inner", "b b b_1 Full on"])]
#[case::full_outer("FROM a FULL OUTER JOIN b ON a.i = b.i", &["a a a_0 Inner", "b b b_1 Full on"])]
#[case::cross("FROM a CROSS JOIN b", &["a a a_0 Inner", "b b b_1 Inner"])]
#[case::a_comma("FROM a x, b y WHERE x.i = y.i", &["a x x Inner", "b y y Inner"])]
#[case::a_comma_and_a_name_with_its_index("FROM a, b WHERE a.i = 1", &["a a a_0 Inner", "b b b_1 Inner"])]
#[case::a_comma_and_one_alias("FROM a, b y", &["a a a_0 Inner", "b y y Inner"])]
#[case::a_comma_and_a_join("FROM a, b CROSS JOIN c", &["a a a_0 Inner", "b b b_1 Inner", "c c c_2 Inner"])]
#[case::three("FROM a x JOIN b y ON x.i = y.i LEFT JOIN c z ON z.j = y.j", &["a x x Inner", "b y y Inner on", "c z z Left on"])]
#[case::a_select("FROM a x JOIN (SELECT i FROM b) y ON x.i = y.i", &["a x x Inner", "(b) y y Inner on"])]
fn tables_are_joined(#[case] from: &str, #[case] expected: &[&str]) {
    assert_eq!(tables(&format!("SELECT * {from}")), expected);
}

/// An index may still have the name of a join as its alias.
#[test]
fn an_alias_may_be_a_word_of_a_join() {
    let select = select_of("SELECT left.k FROM ex left WHERE left.k = 1");

    assert_eq!(select.index, "ex");
    assert_eq!(select.columns, select_of("SELECT k FROM ex").columns);
}

#[test]
fn what_keeps_rows_without_a_match() {
    let kept = [How::Inner, How::Left, How::Right, How::Full]
        .map(|how| (how.keeps_left(), how.keeps_right()));

    assert_eq!(
        kept,
        [(false, false), (true, false), (false, true), (true, true)]
    );
}

#[rstest]
#[case::two("SELECT k FROM a, b", "a,b")]
#[case::with_clauses("SELECT k FROM a, b, c-* WHERE i = 1 ORDER BY k LIMIT 3", "a,b,c-*")]
#[case::everything("SELECT * FROM `a.b`, c", "a.b,c")]
#[case::a_field_that_starts_like_an_index("SELECT ab.k FROM a, b", "a,b")]
fn indices_with_commas_between_them_are_one_expression(#[case] sql: &str, #[case] index: &str) {
    let select = select_of(sql);
    assert_eq!((select.index.as_str(), select.tables.len()), (index, 0));
}

#[rstest]
#[case::no_table("SELECT x.i FROM a x JOIN ON x.i = 1", SqlError::parser("ON", 27))]
#[case::nothing_after_on("SELECT x.i FROM a x JOIN b y ON", SqlError::eof())]
#[case::using("SELECT x.i FROM a x JOIN b USING (i)", SqlError::parser("USING", 32))]
#[case::natural("SELECT x.i FROM a NATURAL JOIN b", SqlError::parser("NATURAL", 25))]
#[case::no_select("SELECT x.i FROM (a) x", SqlError::parser("a", 18))]
#[case::no_name(
    "SELECT x.i FROM a x JOIN (SELECT i FROM b) ON x.i = 1",
    SqlError::semantic("Every subquery that is joined must have an alias")
)]
fn what_does_not_join_is_refused(#[case] sql: &str, #[case] expected: SqlError) {
    assert_eq!(parse(sql), Err(expected));
}
