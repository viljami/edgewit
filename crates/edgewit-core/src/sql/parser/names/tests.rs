use rstest::rstest;

use crate::sql::{
    SqlError,
    expression::Expr,
    parser::{Select, Statement, parse, select_of},
};

/// The columns' names, the groups and what the rows are ordered by.
fn names(sql: &str) -> (Vec<String>, Vec<String>, Vec<String>) {
    let Select {
        columns,
        group,
        order,
        ..
    } = select_of(sql);
    let columns = match columns {
        crate::sql::parser::Columns::Named(columns) => columns
            .iter()
            .map(|column| column.item.name().to_owned())
            .collect(),
        crate::sql::parser::Columns::All => vec!["*".to_owned()],
    };
    (
        columns,
        group,
        order.into_iter().map(|order| order.field).collect(),
    )
}

#[rstest]
#[case::an_alias("SELECT e.k FROM ex e ORDER BY e.n")]
#[case::an_alias_with_as("SELECT e.k FROM ex AS e ORDER BY e.n")]
#[case::the_index("SELECT ex.k FROM ex ORDER BY ex.n")]
#[case::the_index_beside_an_alias("SELECT ex.k FROM ex e ORDER BY e.n")]
#[case::quoted("SELECT e.k FROM `ex` `e` ORDER BY e.n")]
#[case::quoted_parts("SELECT `e`.`k` FROM ex e ORDER BY e.`n`")]
fn a_field_is_named_by_its_index(#[case] sql: &str) {
    assert_eq!(
        names(sql),
        (vec!["k".to_owned()], vec![], vec!["n".to_owned()])
    );
}

#[test]
fn every_field_of_an_alias_is_every_field() {
    assert_eq!(names("SELECT e.* FROM ex e").0, ["*"]);
}

#[rstest]
#[case::another_name("SELECT o.x FROM ex e", "o.x")]
#[case::no_alias("SELECT o.x FROM ex WHERE o.x = 1", "o.x")]
#[case::from_in_a_function("SELECT extract(DAY FROM ts.at) FROM ex", "extract(DAY FROM ts.at)")]
fn other_names_with_a_dot_stay(#[case] sql: &str, #[case] expected: &str) {
    assert_eq!(names(sql).0, [expected]);
}

#[test]
fn the_name_of_an_index_with_a_dot_stays() {
    assert_eq!(select_of("SELECT k FROM logs.a logs").index, "logs.a");
}

#[rstest]
#[case::by_alias("SELECT k AS z, count(*) AS c FROM a GROUP BY z ORDER BY c")]
#[case::by_place("SELECT k, count(*) FROM a GROUP BY 1 ORDER BY 2")]
fn groups_and_orders_name_columns(#[case] sql: &str) {
    let (_, group, order) = names(sql);

    assert_eq!(
        (group, order),
        (vec!["k".to_owned()], vec!["count(*)".to_owned()])
    );
}

#[test]
fn an_order_by_the_alias_of_an_expression_is_by_the_expression() {
    let select = select_of("SELECT abs(n) AS size FROM a ORDER BY size");

    assert_eq!(
        select
            .order
            .into_iter()
            .map(|order| order.expr)
            .collect::<Vec<_>>(),
        [Expr::Call(
            "abs".to_owned(),
            vec![Expr::Field("n".to_owned())]
        )]
    );
}

#[test]
fn distinct_rows_are_groups_of_their_columns() {
    let (columns, group, _) = names("SELECT DISTINCT k, n FROM a");

    assert_eq!(
        (columns.as_slice(), group.as_slice()),
        (
            &["k".to_owned(), "n".to_owned()][..],
            &["k".to_owned(), "n".to_owned()][..]
        )
    );
}

#[test]
fn a_column_may_be_called_distinct() {
    assert_eq!(names("SELECT distinct FROM a").0, ["distinct"]);
}

#[rstest]
#[case::everything("SELECT DISTINCT * FROM a", "DISTINCT of more than fields")]
#[case::an_expression("SELECT DISTINCT abs(n) FROM a", "DISTINCT of more than fields")]
#[case::a_group(
    "SELECT abs(n) AS s, count(*) FROM a GROUP BY s",
    "An expression in GROUP BY"
)]
fn expressions_are_no_groups_yet(#[case] sql: &str, #[case] what: &str) {
    assert_eq!(
        parse(sql).map(|statement| matches!(statement, Statement::Select(_))),
        Err(SqlError::unsupported(what))
    );
}
