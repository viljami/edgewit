use rstest::rstest;
use serde_json::{Value, json};

use super::{Command, Query, explained, parse};
use crate::{
    ppl::{
        syntax,
        terms::{self, Comparison, Term},
    },
    sql::{
        SqlError,
        expression::{Aggregate, Expr, Function, Join},
        parser::{Column, Columns, Expression, Item, Op, Order, Select, compared},
    },
};

fn owned(text: &str) -> String {
    text.to_owned()
}

fn field(name: &str) -> Expr {
    Expr::Field(owned(name))
}

fn literal(value: Value) -> Expr {
    Expr::Literal(value)
}

/// A column that counts the rows, or the values of `field` once each.
fn counted(of: Option<&str>, name: &str, alias: Option<&str>) -> Column {
    let aggregate = Aggregate {
        function: Function::Count,
        argument: of.map(field),
        distinct: of.is_some(),
        filter: None,
        time: None,
    };
    Column {
        item: Item::Expression(Expression {
            expr: aggregate.into(),
            name: owned(name),
        }),
        alias: alias.map(owned),
    }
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
            alias: None,
            terms: vec![Term::Field(
                owned("k"),
                Comparison::Equal,
                terms::Value {
                    text: owned("a"),
                    is_quoted: true,
                    is_number: false,
                }
            )],
            filter: None,
            commands: vec![
                Command::Where(Expr::Join(
                    Join::And,
                    Box::new(compared("n", Op::Ge, json!(1))),
                    Box::new(Expr::Not(Box::new(Expr::Call(
                        owned("isnull"),
                        vec![field("t")]
                    )))),
                )),
                Command::Fields {
                    exclude: true,
                    names: vec![owned("t")]
                },
                Command::Sort(vec![
                    Order {
                        field: owned("n"),
                        expr: Expr::Field(owned("n")),
                        ascending: false,
                        nulls_first: false
                    },
                    Order {
                        field: owned("k"),
                        expr: Expr::Field(owned("k")),
                        ascending: true,
                        nulls_first: true
                    },
                ]),
                Command::Head { count: 5, from: 2 },
                Command::Rename(vec![(owned("k"), owned("key"))]),
                Command::Stats(Box::new(Select {
                    columns: Columns::Named(vec![
                        counted(None, "count()", Some("c")),
                        counted(Some("k"), "dc(k)", None),
                        Column {
                            item: Item::Field(owned("key")),
                            alias: None
                        },
                    ]),
                    group: vec![field("key")],
                    ..Select::default()
                })),
            ],
        })
    );
}

#[rstest]
#[case::double_equals("k == 'a'", compared("k", Op::Eq, json!("a")))]
#[case::bare_field("b", field("b"))]
#[case::in_list("k in ('a', 1)", Expr::In(Box::new(field("k")), vec![literal(json!("a")), literal(json!(1))]))]
#[case::like("like(k, 'A%')", Expr::Like(Box::new(field("k")), Box::new(literal(json!("A%")))))]
#[case::not_null("isnotnull(n)", Expr::Call(owned("isnotnull"), vec![field("n")]))]
#[case::or("k = 1 or k = 2", Expr::Join(
    Join::Or,
    Box::new(compared("k", Op::Eq, json!(1))),
    Box::new(compared("k", Op::Eq, json!(2))),
))]
#[case::a_function("length(k) > n", Expr::Compare(
    Op::Gt,
    Box::new(Expr::Call(owned("length"), vec![field("k")])),
    Box::new(field("n")),
))]
fn conditions_are_read(#[case] condition: &str, #[case] expected: Expr) {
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
fn bad_queries_are_refused(#[case] query: &str, #[case] error: SqlError) {
    assert_eq!(parse(query), Err(error));
}

#[test]
fn a_sort_has_its_direction_before_or_behind_the_field() {
    let refused = |query: &str| parse(&format!("source=a | sort {query}")).is_err();
    assert!(!refused("- n") && !refused("n desc") && !refused("n asc"));
    assert!(refused("- n desc") && refused("+ n asc"));
}

#[rstest]
#[case::nothing("source=a", None)]
#[case::a_word_that_starts_so("explained source=a", None)]
#[case::alone("explain", None)]
#[case::plain("explain source=a", Some(("standard", "source=a")))]
#[case::spaces_and_capitals(" EXPLAIN\n  source=a", Some(("standard", "source=a")))]
#[case::a_mode("explain Cost source=a", Some(("cost", "source=a")))]
#[case::a_word_to_search_for("explain plain source=a", Some(("standard", "plain source=a")))]
fn an_explanation_is_told_from_a_query(
    #[case] query: &str,
    #[case] expected: Option<(&str, &str)>,
) {
    let asked = explained(query);
    let asked = asked.as_ref().map(|(mode, query)| (mode.as_str(), *query));

    assert_eq!(asked, expected);
}
