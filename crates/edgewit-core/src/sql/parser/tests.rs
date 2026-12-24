use rstest::rstest;
use serde_json::{Value, json};

use super::{
    Aggregate, Column, Columns, Condition, Function, Item, Op, Order, Select, Statement, compared,
    parse,
};
use crate::sql::{
    SqlError,
    expression::{Expr, Join},
};

fn field(name: &str) -> String {
    name.to_owned()
}

fn read(name: &str) -> Expr {
    Expr::Field(field(name))
}

fn value(value: Value) -> Expr {
    Expr::Literal(value)
}

fn not(expr: Expr) -> Expr {
    Expr::Not(Box::new(expr))
}

fn select(sql: &str) -> Result<Select, SqlError> {
    parse(sql).map(|statement| match statement {
        Statement::Select(select) => *select,
        other => panic!("not a SELECT: {other:?}"),
    })
}

fn column(name: &str, alias: Option<&str>) -> Column {
    Column {
        item: Item::Field(field(name)),
        alias: alias.map(field),
    }
}

#[test]
fn a_full_select_is_read() {
    let select = select(
        "select k AS key, `o.x` from logs-* where n >= 1 and not (k in ('a', \"b\") or t like 'a%') \
         order by n desc nulls first, k limit 5 offset 2;",
    );

    assert_eq!(
        select,
        Ok(Select {
            columns: Columns::Named(vec![column("k", Some("key")), column("o.x", None),]),
            index: field("logs-*"),
            filter: Some(Expr::Join(
                Join::And,
                Box::new(compared("n", Op::Ge, json!(1))),
                Box::new(not(Expr::Join(
                    Join::Or,
                    Box::new(Expr::In(
                        Box::new(read("k")),
                        vec![Expr::Literal(json!("a")), Expr::Literal(json!("b"))]
                    )),
                    Box::new(Expr::Like(
                        Box::new(read("t")),
                        Box::new(value(json!("a%")))
                    )),
                ))),
            )),
            group: vec![],
            having: None,
            order: vec![
                Order {
                    field: field("n"),
                    expr: Expr::Field(field("n")),
                    ascending: false,
                    nulls_first: true
                },
                Order {
                    field: field("k"),
                    expr: Expr::Field(field("k")),
                    ascending: true,
                    nulls_first: true
                },
            ],
            limit: Some(5),
            offset: 2,
        })
    );
}

#[rstest]
#[case::star("SELECT * FROM a", Columns::All)]
#[case::bare_alias("SELECT k key FROM a", Columns::Named(vec![column("k", Some("key"))]))]
fn columns_are_read(#[case] sql: &str, #[case] columns: Columns) {
    assert_eq!(select(sql).map(|select| select.columns), Ok(columns));
}

#[rstest]
#[case::is_not_null("x IS NOT NULL", not(Expr::IsNull(Box::new(read("x")))))]
#[case::not_between("x NOT BETWEEN 1 AND 2.5", not(Expr::Between(Box::new(read("x")), Box::new(value(json!(1))), Box::new(value(json!(2.5))))))]
#[case::not_equal("x <> true", compared("x", Op::Ne, json!(true)))]
#[case::a_function("abs(x) < y", Expr::Compare(Op::Lt, Box::new(Expr::Call(field("abs"), vec![read("x")])), Box::new(read("y"))))]
fn conditions_are_read(#[case] condition: &str, #[case] expected: Expr) {
    let read = select(&format!("SELECT * FROM a WHERE {condition}"));

    assert_eq!(read.map(|select| select.filter), Ok(Some(expected)));
}

#[test]
fn mysql_limit_takes_the_offset_first() {
    let read = select("SELECT * FROM a LIMIT 3, 4");

    assert_eq!(
        read.map(|select| (select.offset, select.limit)),
        Ok((3, Some(4)))
    );
}

#[rstest]
#[case::missing_columns("SELECT FROM sq", SqlError::parser("FROM", 11))]
#[case::early_end("SELECT k FROM sq WHERE", SqlError::eof())]
#[case::not_a_query("SELEC", SqlError::not_a_query("SELEC"))]
#[case::trailing("SELECT k FROM sq sq sq", SqlError::parser("sq", 22))]
#[case::show(
    "SHOW TABLES",
    SqlError::illegal_argument("Expected syntax example: 'SHOW TABLES LIKE <table pattern>'")
)]
#[case::describe(
    "DESCRIBE sq",
    SqlError::illegal_argument(
        "Expected syntax example: 'DESCRIBE TABLES LIKE <table pattern> [COLUMNS LIKE <column pattern>]'"
    )
)]
fn bad_statements_are_refused_as_opensearch_refuses_them(
    #[case] sql: &str,
    #[case] error: SqlError,
) {
    assert_eq!(parse(sql), Err(error));
}

#[test]
fn a_grouped_select_is_read() {
    let read = select(
        "SELECT k, count(*) AS c, avg(n), COUNT(DISTINCT t) FROM sq GROUP BY k HAVING c > 1 ORDER BY count(*) DESC",
    );

    let aggregate = |function, field: Option<&str>, distinct, name: &str| Column {
        item: Item::Aggregate(Aggregate {
            function,
            field: field.map(str::to_owned),
            distinct,
            name: name.to_owned(),
        }),
        alias: None,
    };
    let mut counted = aggregate(Function::Count, None, false, "count(*)");
    counted.alias = Some(field("c"));
    assert_eq!(
        read.map(|select| (select.columns, select.group, select.having, select.order)),
        Ok((
            Columns::Named(vec![
                column("k", None),
                counted,
                aggregate(Function::Avg, Some("n"), false, "avg(n)"),
                aggregate(Function::Count, Some("t"), true, "COUNT(DISTINCT t)"),
            ]),
            vec![field("k")],
            Some(Condition::Compare {
                field: field("c"),
                op: Op::Gt,
                value: json!(1)
            }),
            vec![Order {
                field: field("count(*)"),
                expr: Expr::Field(field("count(*)")),
                ascending: false,
                nulls_first: false
            }],
        ))
    );
}

#[rstest]
#[case::show("SHOW TABLES LIKE lo%_", Statement::ShowTables(field("lo%_")), "lo*?")]
#[case::describe(
    "DESCRIBE TABLES LIKE sq COLUMNS LIKE o%",
    Statement::Describe { tables: field("sq"), columns: Some(field("o%")) },
    "sq"
)]
fn catalog_statements_are_read(
    #[case] sql: &str,
    #[case] statement: Statement,
    #[case] index: &str,
) {
    let read = parse(sql);

    assert_eq!(read.as_ref().map(Statement::index), Ok(field(index)));
    assert_eq!(read, Ok(statement));
}
