use rstest::rstest;

use crate::sql::{
    SqlError,
    parser::{Columns, Select, parse, select_of},
};

/// The names of the columns with their aliases.
fn names(select: &Select) -> Vec<String> {
    let Columns::Named(columns) = &select.columns else {
        return vec!["*".to_owned()];
    };
    columns
        .iter()
        .map(|column| match &column.alias {
            Some(alias) => format!("{} AS {alias}", column.item.name()),
            None => column.item.name().to_owned(),
        })
        .collect()
}

/// Everything of a statement but the names of its columns.
fn meaning(mut select: Select) -> (Select, Vec<crate::sql::expression::Expr>) {
    let shown = match std::mem::take(&mut select.columns) {
        Columns::All => Vec::new(),
        Columns::Named(columns) => columns.iter().map(|column| column.item.expr()).collect(),
    };
    for order in &mut select.order {
        order.field.clear();
    }
    (select, shown)
}

#[rstest]
#[case::a_name("SELECT t.n FROM (SELECT k AS n FROM ex) AS t", "SELECT k FROM ex", &["n"])]
#[case::an_expression("SELECT n + 1 AS m FROM (SELECT a * 2 AS n FROM ex) t", "SELECT a * 2 + 1 FROM ex", &["n + 1 AS m"])]
#[case::everything("SELECT * FROM (SELECT * FROM ex WHERE a > 1) t", "SELECT * FROM ex WHERE a > 1", &["*"])]
#[case::every_column("SELECT * FROM (SELECT a, b AS c, a + 1 FROM ex) t", "SELECT a, b, a + 1 FROM ex", &["a", "c", "a + 1"])]
#[case::conditions("SELECT a FROM (SELECT a, b FROM ex WHERE a > 1) t WHERE t.b < 2", "SELECT a FROM ex WHERE a > 1 AND b < 2", &["a"])]
#[case::a_condition_around("SELECT n FROM (SELECT a AS n FROM ex) t WHERE n < 2", "SELECT a FROM ex WHERE a < 2", &["n"])]
#[case::groups(
    "SELECT u, sum(n) FROM (SELECT upper(k) AS u, n FROM ex) t GROUP BY u HAVING sum(n) > 1",
    "SELECT upper(k), sum(n) FROM ex GROUP BY upper(k) HAVING sum(n) > 1",
    &["u", "sum(n)"]
)]
#[case::an_order(
    "SELECT DISTINCT n FROM (SELECT a AS n FROM ex ORDER BY b) t ORDER BY n DESC LIMIT 2 OFFSET 1",
    "SELECT DISTINCT a FROM ex ORDER BY a DESC LIMIT 2 OFFSET 1",
    &["n"]
)]
#[case::two("SELECT x.k FROM (SELECT t.a AS k FROM (SELECT a FROM ex) t) x", "SELECT a FROM ex", &["k"])]
#[case::in_an_object("SELECT o.x FROM (SELECT p AS o FROM ex) t", "SELECT p.x FROM ex", &["o.x"])]
#[case::in_an_object_of_two("SELECT o.x FROM (SELECT o FROM (SELECT o FROM ex) t) u", "SELECT o.x FROM ex", &["o.x"])]
#[case::a_name_as_written("SELECT `a * 2` FROM (SELECT a * 2 FROM ex) t", "SELECT a * 2 FROM ex", &["a * 2"])]
fn a_select_of_a_select_is_one(#[case] sql: &str, #[case] same: &str, #[case] columns: &[&str]) {
    let select = select_of(sql);

    assert_eq!(names(&select), columns);
    assert_eq!(meaning(select), meaning(select_of(same)));
}

#[rstest]
#[case::a_limit("SELECT a FROM ex LIMIT 1")]
#[case::an_offset("SELECT a FROM ex OFFSET 1")]
#[case::groups("SELECT a FROM ex GROUP BY a")]
#[case::rows_once("SELECT DISTINCT a FROM ex")]
#[case::no_index("SELECT 1 AS a")]
#[case::a_join("SELECT x.a FROM ex x JOIN ey y ON x.a = y.a")]
fn rows_that_must_be_known_first_are_read(#[case] inner: &str) {
    let select = select_of(&format!("SELECT a FROM ({inner}) t"));

    assert_eq!((select.index.as_str(), select.tables.len()), ("", 1));
}

#[rstest]
#[case::a_column("SELECT b FROM (SELECT a FROM ex) t", "b")]
#[case::a_condition("SELECT a FROM (SELECT a FROM ex) t WHERE b = 1", "b")]
#[case::the_name_before_its_alias("SELECT t.a FROM (SELECT a AS n FROM ex) t", "a")]
#[case::in_an_expression("SELECT n.x FROM (SELECT a + 1 AS n FROM ex) t", "n.x")]
fn a_field_that_is_not_shown_is_unknown(#[case] sql: &str, #[case] name: &str) {
    assert_eq!(parse(sql), Err(SqlError::unknown_field(name)));
}
