use rstest::rstest;

use super::{Aggregate, Call, Function, Percent};
use crate::{
    mapping::FieldType,
    sql::{
        SqlError,
        expression::{Dialect, Expr},
        kind::Kind,
    },
};

fn field_kind(name: &str) -> Result<Kind, SqlError> {
    Ok(match name {
        "k" => FieldType::Keyword.into(),
        "n" => FieldType::Integer.into(),
        "e" => FieldType::Float.into(),
        "b" => FieldType::Boolean.into(),
        "ts" => Kind::TIMESTAMP,
        "nothing" => Kind::Undefined,
        other => return Err(SqlError::unknown_field(other)),
    })
}

/// The type of `name(field)` in `dialect`, or why it is refused.
fn kind(name: &str, field: &str, dialect: Dialect) -> Result<Kind, String> {
    let (function, distinct) =
        Function::named(name, dialect).ok_or_else(|| "no function".to_owned())?;
    let aggregate = Aggregate {
        function,
        argument: Some(Expr::Field(field.to_owned())),
        distinct,
        filter: None,
        time: None,
    };
    let call = Call::new(aggregate, dialect, &field_kind);
    call.map(|call| call.kind).map_err(|error| error.details)
}

/// The types and refusals of OpenSearch 3.10.
#[rstest]
#[case::a_count("COUNT", "k", Ok(FieldType::Long.into()))]
#[case::a_sum("sum", "n", Ok(FieldType::Integer.into()))]
#[case::a_sum_of_nothing("sum", "nothing", Ok(FieldType::Integer.into()))]
#[case::a_sum_of_fractions("sum", "e", Ok(FieldType::Float.into()))]
#[case::a_sum_of_text(
    "sum",
    "k",
    Err("sum function expected {[INTEGER],[LONG],[FLOAT],[DOUBLE]}, but got [STRING]")
)]
#[case::a_mean("avg", "n", Ok(FieldType::Double.into()))]
#[case::a_mean_of_times("avg", "ts", Ok(Kind::TIMESTAMP))]
#[case::a_mean_of_flags(
    "avg",
    "b",
    Err("avg function expected {[DOUBLE],[DATE],[TIME],[TIMESTAMP]}, but got [BOOLEAN]")
)]
#[case::the_greatest_time("max", "ts", Ok(Kind::TIMESTAMP))]
#[case::the_greatest_text("max", "k", Ok(FieldType::Keyword.into()))]
#[case::the_least_flag(
    "min",
    "b",
    Err(
        "min function expected {[INTEGER],[LONG],[FLOAT],[DOUBLE],[STRING],[DATE],[TIME],[TIMESTAMP]}, but got [BOOLEAN]"
    )
)]
#[case::a_variance("variance", "n", Ok(FieldType::Double.into()))]
#[case::a_variance_of_text(
    "variance",
    "k",
    Err("var_pop function expected {[DOUBLE]}, but got [STRING]")
)]
#[case::a_deviation("stddev_samp", "n", Ok(FieldType::Double.into()))]
#[case::a_percentile("percentile", "n", Ok(FieldType::Integer.into()))]
#[case::no_earliest("earliest", "k", Err("no function"))]
#[case::no_latest("latest", "k", Err("no function"))]
#[case::no_row_number("row_number", "k", Err("no function"))]
#[case::a_percentile_of_text(
    "percentile",
    "k",
    Err(
        "percentile_approx function expected {[INTEGER,DOUBLE],[INTEGER,DOUBLE,DOUBLE],[LONG,DOUBLE],[LONG,DOUBLE,DOUBLE],[FLOAT,DOUBLE],[FLOAT,DOUBLE,DOUBLE],[DOUBLE,DOUBLE],[DOUBLE,DOUBLE,DOUBLE]}, but got [STRING,DOUBLE]"
    )
)]
#[case::one_of_ppl("dc", "n", Err("no function"))]
fn aggregates_of_sql_have_types(
    #[case] name: &str,
    #[case] field: &str,
    #[case] expected: Result<Kind, &str>,
) {
    let found = kind(name, field, Dialect::Sql);

    assert_eq!(found, expected.map_err(str::to_owned));
}

#[rstest]
#[case::a_sum("sum", "n", Ok(FieldType::Long.into()))]
#[case::a_sum_of_fractions("sum", "e", Ok(FieldType::Double.into()))]
#[case::a_sum_of_text("sum", "k", Ok(FieldType::Double.into()))]
#[case::a_sum_of_times(
    "sum",
    "ts",
    Err("Aggregation function SUM expects field type {[INTEGER]|[DOUBLE]}, but got [TIMESTAMP]")
)]
#[case::a_mean_of_flags(
    "avg",
    "b",
    Err("Aggregation function AVG expects field type {[INTEGER]|[DOUBLE]}, but got [BOOLEAN]")
)]
#[case::the_greatest_flag("max", "b", Ok(FieldType::Boolean.into()))]
#[case::a_median("median", "n", Ok(FieldType::Integer.into()))]
#[case::the_first("first", "ts", Ok(Kind::TIMESTAMP))]
#[case::values("values", "n", Ok(Kind::list(FieldType::Keyword)))]
#[case::distinct("distinct_count", "k", Ok(FieldType::Long.into()))]
#[case::one_of_sql("stddev", "n", Err("no function"))]
fn aggregates_of_ppl_have_types(
    #[case] name: &str,
    #[case] field: &str,
    #[case] expected: Result<Kind, &str>,
) {
    let found = kind(name, field, Dialect::Ppl);

    assert_eq!(found, expected.map_err(str::to_owned));
}

#[test]
fn an_unknown_field_is_refused() {
    let details = SqlError::unknown_field("nope").details;

    assert_eq!(kind("max", "nope", Dialect::Sql), Err(details));
}

#[rstest]
#[case::all(100.0, true)]
#[case::none(0.0, true)]
#[case::more(100.5, false)]
#[case::less(-1.0, false)]
fn a_percent_is_a_part_of_a_hundred(#[case] percent: f64, #[case] expected: bool) {
    let found = Percent::new(percent).map(Percent::value);

    assert_eq!(found, expected.then_some(percent));
}

/// Only an aggregate that reads the time without naming it says so.
#[rstest]
#[case::the_default(Some("@timestamp"), "@timestamp", true)]
#[case::another_field(Some("@timestamp"), "k", false)]
#[case::a_time_of_its_own(Some("ts"), "@timestamp", false)]
#[case::no_time(None, "@timestamp", false)]
fn a_time_that_nobody_named_is_missing(
    #[case] time: Option<&str>,
    #[case] missing: &str,
    #[case] expected: bool,
) {
    let field = |name: &str| Expr::Field(name.to_owned());
    let aggregate = Aggregate {
        function: Function::Latest,
        argument: Some(field("k")),
        distinct: false,
        filter: None,
        time: time.map(field),
    };

    assert_eq!(aggregate.unnamed(missing).is_some(), expected);
}
