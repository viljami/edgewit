use rstest::rstest;
use serde_json::json;

use crate::{
    ppl::{
        parser::{Command, parse},
        syntax,
    },
    sql::{
        SqlError,
        expression::{Expr, Step},
        parser::{Columns, Select},
    },
};

fn stats(text: &str) -> Result<Select, SqlError> {
    parse(&format!("source=a | stats {text}")).map(|query| {
        match query.commands.into_iter().next() {
            Some(Command::Stats(select)) => *select,
            other => panic!("no stats: {other:?}"),
        }
    })
}

/// The columns' names, an alias after its name.
fn names(select: &Select) -> Vec<String> {
    let Columns::Named(columns) = &select.columns else {
        return Vec::new();
    };
    columns
        .iter()
        .map(|column| match &column.alias {
            Some(alias) => format!("{} as {alias}", column.item.name()),
            None => column.item.name().to_owned(),
        })
        .collect()
}

#[rstest]
#[case::as_written("sum( n+1 ), count", &["sum( n+1 )", "count"])]
#[case::aliases("dc(k) as d, avg(n) by k", &["dc(k) as d", "avg(n)", "k"])]
#[case::a_span("count() by span(ts, 1h) as h, k", &["count()", "span(ts,1h) as h", "k"])]
#[case::a_span_last("count() by k, span(n, 5)", &["count()", "span(n,5)", "k"])]
#[case::settings("partitions=2 bucket_nullable=true count() by k", &["count()", "k"])]
fn columns_are_named(#[case] text: &str, #[case] expected: &[&str]) {
    assert_eq!(
        stats(text).map(|select| names(&select)),
        Ok(expected.iter().map(|name| (*name).to_owned()).collect())
    );
}

#[test]
fn rows_go_by_the_fields_before_the_span() {
    let found = stats("count() by span(ts, 12h), k").unwrap_or_default();

    let span = Expr::Span(
        Box::new(Expr::Field("ts".to_owned())),
        Step::read("12h").unwrap_or_else(|| panic!("a step")),
    );
    assert_eq!(found.group, [Expr::Field("k".to_owned()), span.clone()]);
    // A time without a value is in no step.
    assert_eq!(
        found.having,
        Some(Expr::Not(Box::new(Expr::IsNull(Box::new(span)))))
    );
}

#[rstest]
#[case::by_default("count() by k", 0)]
#[case::a_step_of_a_number("count() by span(n, 2)", 0)]
#[case::refused("bucket_nullable=false count() by k, span(n, 2)", 2)]
fn groups_without_a_value_stay_unless_refused(#[case] text: &str, #[case] conditions: usize) {
    let having = stats(text).unwrap_or_default().having;

    let shown = format!("{having:?}");
    assert_eq!(shown.matches("IsNull").count(), conditions);
}

#[test]
fn a_count_of_a_condition_counts_the_rows_that_meet_it() {
    let found = stats("count(eval(n > 1)) as c").unwrap_or_default();

    let mut aggregates = Vec::new();
    if let Columns::Named(columns) = &found.columns {
        columns[0].item.expr().aggregates(&mut aggregates);
    }
    let condition = crate::sql::parser::compared("n", crate::sql::parser::Op::Gt, json!(1));
    assert_eq!(aggregates[0].filter, Some(condition));
    assert_eq!(aggregates[0].argument, None);
}

#[rstest]
#[case::a_function("count() by upper(k)", "(", "count() by upper(")]
#[case::a_sum("sum(n) + 1", "+", "sum(n) +")]
#[case::two_spans(
    "count() by span(n, 1), span(n, 2)",
    "(",
    "count() by span(n, 1), span("
)]
#[case::a_field_after_the_span("count() by k, span(n, 1), b", ",", "count() by k, span(n, 1),")]
#[case::a_space_in_the_step("count() by span(ts, 1 day)", "day", "count() by span(ts, 1 day")]
#[case::no_unit("count() by span(ts, 1zz)", "1", "count() by span(ts, 1")]
#[case::no_step("count() by span(ts, k)", "k", "count() by span(ts, k")]
#[case::another_name("stddev(n)", "stddev", "stddev")]
#[case::a_star("count(*)", "*", "count(*")]
#[case::no_percent("percentile(n)", ")", "percentile(n)")]
#[case::too_many_percent("percentile(n, 200)", "200", "percentile(n, 200")]
fn what_does_not_read_is_refused(#[case] text: &str, #[case] token: &str, #[case] before: &str) {
    assert_eq!(
        stats(text),
        Err(syntax(token, &format!("source=a | stats {before}")))
    );
}
