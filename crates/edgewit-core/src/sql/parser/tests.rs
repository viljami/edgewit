use rstest::rstest;
use serde_json::json;

use super::{Column, Columns, Condition, Op, Order, Select, parse};
use crate::sql::SqlError;

fn field(name: &str) -> String {
    name.to_owned()
}

#[test]
fn a_full_select_is_read() {
    let select = parse(
        "select k AS key, `o.x` from logs-* where n >= 1 and not (k in ('a', \"b\") or t like 'a%') \
         order by n desc nulls first, k limit 5 offset 2;",
    );

    assert_eq!(
        select,
        Ok(Select {
            columns: Columns::Named(vec![
                Column {
                    field: field("k"),
                    alias: Some(field("key"))
                },
                Column {
                    field: field("o.x"),
                    alias: None
                },
            ]),
            index: field("logs-*"),
            filter: Some(Condition::And(
                Box::new(Condition::Compare {
                    field: field("n"),
                    op: Op::Ge,
                    value: json!(1)
                }),
                Box::new(Condition::Not(Box::new(Condition::Or(
                    Box::new(Condition::In {
                        field: field("k"),
                        values: vec![json!("a"), json!("b")],
                        negated: false
                    }),
                    Box::new(Condition::Like {
                        field: field("t"),
                        pattern: field("a%"),
                        negated: false
                    }),
                )))),
            )),
            order: vec![
                Order {
                    field: field("n"),
                    ascending: false,
                    nulls_first: true
                },
                Order {
                    field: field("k"),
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
#[case::bare_alias("SELECT k key FROM a", Columns::Named(vec![Column { field: field("k"), alias: Some(field("key")) }]))]
fn columns_are_read(#[case] sql: &str, #[case] columns: Columns) {
    assert_eq!(parse(sql).map(|select| select.columns), Ok(columns));
}

#[rstest]
#[case::is_not_null("x IS NOT NULL", Condition::Null { field: field("x"), negated: true })]
#[case::not_between("x NOT BETWEEN 1 AND 2.5", Condition::Between { field: field("x"), low: json!(1), high: json!(2.5), negated: true })]
#[case::not_equal("x <> true", Condition::Compare { field: field("x"), op: Op::Ne, value: json!(true) })]
fn conditions_are_read(#[case] condition: &str, #[case] expected: Condition) {
    let select = parse(&format!("SELECT * FROM a WHERE {condition}"));

    assert_eq!(select.map(|select| select.filter), Ok(Some(expected)));
}

#[test]
fn mysql_limit_takes_the_offset_first() {
    let select = parse("SELECT * FROM a LIMIT 3, 4");

    assert_eq!(
        select.map(|select| (select.offset, select.limit)),
        Ok((3, Some(4)))
    );
}

#[rstest]
#[case::missing_columns("SELECT FROM sq", SqlError::parser("FROM", 11))]
#[case::early_end("SELECT k FROM sq WHERE", SqlError::eof())]
#[case::not_a_query("SELEC", SqlError::not_a_query("SELEC"))]
#[case::trailing("SELECT k FROM sq sq", SqlError::parser("sq", 19))]
fn bad_statements_are_refused_as_opensearch_refuses_them(
    #[case] sql: &str,
    #[case] error: SqlError,
) {
    assert_eq!(parse(sql), Err(error));
}
