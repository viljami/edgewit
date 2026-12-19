use rstest::rstest;
use serde_json::json;

use super::{Command, Query, parse};
use crate::{
    ppl::{syntax, unsupported},
    sql::{
        SqlError,
        parser::{Aggregate, Condition, Function, Op, Order},
    },
};

fn owned(text: &str) -> String {
    text.to_owned()
}

#[test]
fn a_pipeline_is_read() {
    let query = parse(
        "search source=logs-*, other k='a' | where n >= 1 and not isnull(t) | fields - t | sort - n, k \
         | head 5 from 2 | rename k as key | stats count() as c, dc(k) by key",
    );

    assert_eq!(
        query,
        Ok(Query {
            index: owned("logs-*,other"),
            filter: Some(Condition::Compare {
                field: owned("k"),
                op: Op::Eq,
                value: json!("a")
            }),
            commands: vec![
                Command::Where(Condition::And(
                    Box::new(Condition::Compare {
                        field: owned("n"),
                        op: Op::Ge,
                        value: json!(1)
                    }),
                    Box::new(Condition::Not(Box::new(Condition::Null {
                        field: owned("t"),
                        negated: false
                    }))),
                )),
                Command::Fields {
                    exclude: true,
                    names: vec![owned("t")]
                },
                Command::Sort(vec![
                    Order {
                        field: owned("n"),
                        ascending: false,
                        nulls_first: false
                    },
                    Order {
                        field: owned("k"),
                        ascending: true,
                        nulls_first: true
                    },
                ]),
                Command::Head { count: 5, from: 2 },
                Command::Rename(vec![(owned("k"), owned("key"))]),
                Command::Stats {
                    aggregates: vec![
                        (
                            Aggregate {
                                function: Function::Count,
                                field: None,
                                distinct: false,
                                name: owned("count()")
                            },
                            Some(owned("c")),
                        ),
                        (
                            Aggregate {
                                function: Function::Count,
                                field: Some(owned("k")),
                                distinct: true,
                                name: owned("dc(k)")
                            },
                            None,
                        ),
                    ],
                    by: vec![owned("key")],
                },
            ],
        })
    );
}

#[rstest]
#[case::double_equals("k == 'a'", Condition::Compare { field: owned("k"), op: Op::Eq, value: json!("a") })]
#[case::bare_field("b", Condition::Compare { field: owned("b"), op: Op::Eq, value: json!(true) })]
#[case::in_list("k in ('a', 1)", Condition::In { field: owned("k"), values: vec![json!("a"), json!(1)], negated: false })]
#[case::like("like(k, 'A%')", Condition::Like { field: owned("k"), pattern: owned("A%"), negated: false })]
#[case::not_null("isnotnull(n)", Condition::Null { field: owned("n"), negated: true })]
#[case::or("k = 1 or k = 2", Condition::Or(
    Box::new(Condition::Compare { field: owned("k"), op: Op::Eq, value: json!(1) }),
    Box::new(Condition::Compare { field: owned("k"), op: Op::Eq, value: json!(2) }),
))]
fn conditions_are_read(#[case] condition: &str, #[case] expected: Condition) {
    let query = parse(&format!("source=a | where {condition}"));

    assert_eq!(
        query.map(|query| query.commands),
        Ok(vec![Command::Where(expected)])
    );
}

#[test]
fn head_takes_ten_by_default() {
    let query = parse("source=a | head");

    assert_eq!(
        query.map(|query| query.commands),
        Ok(vec![Command::Head { count: 10, from: 0 }])
    );
}

#[rstest]
#[case::unknown("source=a | bogus", syntax("bogus", "source=a | bogus"))]
#[case::empty("", syntax("<EOF>", ""))]
#[case::early_end("source=a | where", syntax("<EOF>", "source=a | where"))]
#[case::later("source=a | parse k '(?<x>.*)'", unsupported("The [parse] command"))]
fn bad_queries_are_refused(#[case] query: &str, #[case] error: SqlError) {
    assert_eq!(parse(query), Err(error));
}
