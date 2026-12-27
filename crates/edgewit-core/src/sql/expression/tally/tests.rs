use rstest::rstest;
use serde_json::{Value, json};

use super::{Answer, Tally};
use crate::{
    mapping::FieldType,
    sql::{
        SqlError,
        expression::{Aggregate, Call, Context, Dialect, Expr, aggregate},
        kind::Kind,
        lexer::tokens,
        parser::select_of,
    },
};

fn field_kind(name: &str) -> Result<Kind, SqlError> {
    Ok(match name {
        "k" => FieldType::Keyword.into(),
        "n" => FieldType::Integer.into(),
        "f" => FieldType::Double.into(),
        "ts" => Kind::TIMESTAMP,
        other => return Err(SqlError::unknown_field(other)),
    })
}

/// The aggregate `text`, typed.
fn call(text: &str, dialect: Dialect) -> Call {
    let aggregate: Aggregate = match dialect {
        Dialect::Ppl => {
            let read = aggregate(&tokens(text).unwrap_or_default(), &mut 0);
            read.unwrap_or_else(|at| panic!("{text} at {at}"))
        }
        Dialect::Sql => {
            let mut found = Vec::new();
            let select = select_of(&format!("SELECT * FROM a ORDER BY {text}"));
            Expr::aggregates(&select.order[0].expr, &mut found);
            found.remove(0)
        }
    };
    Call::new(aggregate, dialect, &field_kind).unwrap_or_else(|error| panic!("{error:?}"))
}

fn rows() -> [Value; 5] {
    [
        json!({"k": "a", "n": 1, "f": 1.5, "ts": "2024-01-31 10:15:30"}),
        json!({"k": "b", "n": 2, "f": 2.5, "ts": "2024-02-29 23:59:59.123"}),
        json!({"k": "a", "n": 3, "ts": "2023-12-31 00:00:00"}),
        json!({"k": "c", "n": -4, "f": 0.5}),
        json!({"k": "10", "n": 5, "f": 9.0, "ts": "1999-07-04 12:00:00"}),
    ]
}

fn of_rows(call: &Call, dialect: Dialect, rows: &[Value]) -> Value {
    let mut tally = Tally::new(call);
    for row in rows {
        let added = tally.add(call, &Context::new(dialect), &|name| row[name].clone());
        assert!(added.is_ok(), "{added:?}");
    }
    tally.value(call)
}

/// What OpenSearch 3.10 answers for these rows, and for none.
#[rstest]
#[case::rows("count(*)", json!(5), json!(0))]
#[case::values("count(f)", json!(4), json!(0))]
#[case::values_once("count(DISTINCT k)", json!(4), json!(0))]
#[case::some_rows("count(*) FILTER(WHERE n > 1)", json!(3), json!(0))]
#[case::a_sum("sum(n)", json!(7), json!(0))]
#[case::a_sum_of_fractions("sum(f)", json!(13.5), json!(0.0))]
#[case::a_mean("avg(n)", json!(1.4), json!(null))]
#[case::a_mean_of_times("avg(ts)", json!("2017-12-08 17:33:52.28"), json!(null))]
#[case::a_mean_of_dates("avg(date(ts))", json!("2017-12-08"), json!(null))]
#[case::a_mean_of_times_of_day("avg(time(ts))", json!("11:33:52.28"), json!(null))]
#[case::the_least("min(n)", json!(-4), json!(null))]
#[case::the_greatest("max(f)", json!(9.0), json!(null))]
#[case::the_latest("max(ts)", json!("2024-02-29 23:59:59.123"), json!(null))]
#[case::an_expression("max(n * 2)", json!(10), json!(null))]
#[case::a_variance("var_pop(n)", json!(9.040_000_000_000_001), json!(null))]
#[case::a_variance_of_a_sample("var_samp(n)", json!(11.3), json!(null))]
#[case::a_deviation("stddev_pop(n)", json!(3.006_659_275_674_582), json!(null))]
#[case::a_deviation_of_a_sample("stddev_samp(n)", json!(3.361_547_262_794_322), json!(null))]
#[case::a_median("percentile(n, 50)", json!(2), json!(null))]
#[case::a_percentile("percentile(f, 90)", json!(9.0), json!(null))]
fn aggregates_of_sql_have_values(
    #[case] text: &str,
    #[case] of_five: Value,
    #[case] of_none: Value,
) {
    let call = call(text, Dialect::Sql);

    assert_eq!(of_rows(&call, Dialect::Sql, &rows()), of_five);
    assert_eq!(of_rows(&call, Dialect::Sql, &[]), of_none);
}

#[rstest]
#[case::a_sum_of_texts("sum(k)", json!(10.0), json!(0.0))]
#[case::values_once("dc(k)", json!(4), json!(0))]
#[case::a_condition("count(eval(n > 1))", json!(3), json!(0))]
#[case::the_first("first(f)", json!(1.5), json!(null))]
#[case::the_last("last(ts)", json!("1999-07-04 12:00:00"), json!(null))]
#[case::a_list("list(f)", json!(["1.5", "2.5", "0.5", "9.0"]), json!(null))]
#[case::values("values(k)", json!(["10", "a", "b", "c"]), json!(null))]
#[case::a_median("median(n)", json!(2), json!(null))]
fn aggregates_of_ppl_have_values(
    #[case] text: &str,
    #[case] of_five: Value,
    #[case] of_none: Value,
) {
    let call = call(text, Dialect::Ppl);

    assert_eq!(of_rows(&call, Dialect::Ppl, &rows()), of_five);
    assert_eq!(of_rows(&call, Dialect::Ppl, &[]), of_none);
}

#[test]
fn a_sample_of_one_has_no_variance() {
    let call = call("var_samp(n)", Dialect::Sql);

    assert_eq!(of_rows(&call, Dialect::Sql, &rows()[..1]), json!(null));
}

#[test]
fn a_list_has_100_values_at_most() {
    let rows: Vec<Value> = (0..150).map(|n| json!({"n": n})).collect();

    let found = of_rows(&call("list(n)", Dialect::Ppl), Dialect::Ppl, &rows);

    let found = found.as_array().cloned().unwrap_or_default();
    assert_eq!((found.len(), found.last()), (100, Some(&json!("99"))));
}

#[test]
fn a_sum_is_nothing_where_it_is_no_zero() {
    let call = Call {
        is_zero: false,
        ..call("sum(n)", Dialect::Ppl)
    };

    assert_eq!(of_rows(&call, Dialect::Ppl, &[]), json!(null));
}

/// Two buckets, as a search answers them.
#[rstest]
#[case::rows("count(*)", json!({}), json!({}), json!(5))]
#[case::values("count(f)", json!({"value": 1}), json!({"value": 3}), json!(4))]
#[case::a_sum("sum(n)", json!({"count": 2, "sum": 3.0}), json!({"count": 3, "sum": 4.0}), json!(7))]
#[case::a_mean("avg(n)", json!({"count": 2, "sum": 3.0}), json!({"count": 3, "sum": 4.0}), json!(1.4))]
#[case::a_variance(
    "var_samp(n)",
    json!({"count": 2, "sum": 3.0, "sum_of_squares": 5.0}),
    json!({"count": 3, "sum": 4.0, "sum_of_squares": 50.0}),
    json!(11.3)
)]
#[case::the_least("min(n)", json!({"value": 1.0}), json!({"value": -4.0}), json!(-4))]
#[case::the_greatest("max(n)", json!({"value": 5.0}), json!({"value": null}), json!(5))]
#[case::the_latest("max(ts)", json!({"value": 1.0}), json!({"value": 1000.0}), json!("1970-01-01 00:00:01"))]
fn buckets_add_up(
    #[case] text: &str,
    #[case] first: Value,
    #[case] second: Value,
    #[case] expected: Value,
) {
    let call = call(text, Dialect::Sql);
    let mut tally = Tally::new(&call);

    tally.merge(
        &call,
        Answer {
            count: 2,
            metric: &first,
        },
    );
    tally.merge(
        &call,
        Answer {
            count: 3,
            metric: &second,
        },
    );

    assert_eq!(tally.value(&call), expected);
}

#[rstest]
#[case::values_once("count(DISTINCT n)", json!({"value": 4}), json!(4))]
#[case::a_percentile("percentile(n, 50)", json!({"values": {"50.0": 2.0}}), json!(2))]
#[case::a_percentile_of_nothing("percentile(n, 50)", json!({"values": {"50.0": null}}), json!(null))]
fn what_one_bucket_knows_is_as_the_search_answers(
    #[case] text: &str,
    #[case] metric: Value,
    #[case] expected: Value,
) {
    let call = call(text, Dialect::Sql);
    let mut tally = Tally::new(&call);

    tally.merge(
        &call,
        Answer {
            count: 5,
            metric: &metric,
        },
    );

    assert_eq!(tally.value(&call), expected);
}

/// The bytes of a text and its place, once for a value that is kept once, and nothing where nothing more is kept.
#[rstest]
#[case::a_count("count(k)", Dialect::Sql, &[0, 0, 0, 0, 0])]
#[case::values_once("count(DISTINCT k)", Dialect::Sql, &[49, 49, 0, 49, 50])]
#[case::values_in_order("values(k)", Dialect::Ppl, &[49, 49, 0, 49, 50])]
#[case::every_value("list(k)", Dialect::Ppl, &[49, 49, 49, 49, 50])]
#[case::the_last("last(k)", Dialect::Ppl, &[1, 0, 0, 0, 1])]
fn a_row_tells_what_it_adds(
    #[case] text: &str,
    #[case] dialect: Dialect,
    #[case] expected: &[usize],
) {
    let call = call(text, dialect);
    let mut tally = Tally::new(&call);

    let grown =
        rows().map(|row| tally.add(&call, &Context::new(dialect), &|name| row[name].clone()));

    let expected: Vec<_> = expected.iter().copied().map(Ok).collect();
    assert_eq!(grown.to_vec(), expected);
}

#[test]
fn a_percentile_tells_how_its_digest_grows() {
    let call = call("percentile(n, 50)", Dialect::Sql);
    let mut tally = Tally::new(&call);
    let start = tally.size();
    assert!(start > size_of::<Tally>());

    let grown: usize = (0..5_000)
        .map(|n| tally.add(&call, &Context::new(Dialect::Sql), &|_| json!(n)))
        .map(Result::unwrap_or_default)
        .sum();

    assert!(grown > 0);
    assert_eq!(tally.size(), start + grown);
}
