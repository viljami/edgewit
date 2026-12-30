//! The counts that OpenSearch hands to a `script_heuristic` in a class of its own, and params that a script replaces.

use std::cell::Cell;

use rstest::rstest;

use super::{context, map, run};
use crate::{
    Script,
    moving::total,
    run::Limits,
    value::{MapKind, Object, Value, show},
};

/// What `script` gives for the counts `few`, 2, and `many`, 7.
fn counted(script: &str) -> String {
    let count = |of| Value::object(Object::Count(of));
    let params = map(vec![("few", count(2)), ("many", count(7))]);
    let limits = Limits {
        bytes: 100_000,
        stop: &|| Ok(()),
        help: &|_, _| Ok(Value::Null),
        taken: &Cell::default(),
    };
    let script = Script::new(script, &context()).unwrap();
    let given = vec![Value::map(MapKind::Hash, params)];
    script.run(given, &limits).map_or_else(
        |report| report.fault.why.unwrap_or_default(),
        |value| show(&value),
    )
}

#[rstest]
#[case::whole("params.many / params.few", "3")]
#[case::with_a_fraction("params.many / 2.0", "3.5")]
#[case::beside_a_long("params.many * 3000000000L", "21000000000")]
#[case::greater(
    "params.many > params.few && params.many > 6 && !(params.few > 2)",
    "true"
)]
#[case::in_order("params.few <= 2 && params.few < 2.5 && params.many >= 7L", "true")]
#[case::equal(
    "params.few == 2 && 2 == params.few && params.few != 3 && params.few != null",
    "true"
)]
#[case::as_text("'' + params.few + params.many.toString()", "27")]
#[case::parts("params.few.longValue() + params.many.doubleValue()", "9.0")]
#[case::beside_nothing(
    "params.few > params.none",
    "Cannot invoke \"Object.getClass()\" because \"right\" is null"
)]
fn a_count_calculates_as_a_number(#[case] script: &str, #[case] expected: &str) {
    assert_eq!(counted(script), expected);
}

#[test]
fn a_script_can_replace_what_it_is_given() {
    let answer = run("params = ['a': 5]; return params.a");
    assert_eq!(answer.unwrap(), "5");
}

/// What a sum keeps of what it lost is `NaN` beside an infinite number, where Java falls back to the plain sum.
#[rstest]
#[case::endless(&[1.0, f64::INFINITY, 2.0], "inf")]
#[case::endless_below(&[f64::NEG_INFINITY, 1.0], "-inf")]
#[case::both(&[f64::INFINITY, f64::NEG_INFINITY], "NaN")]
#[case::small_beside_large(&[1e16, 1.0, 1.0], "10000000000000002")]
fn a_sum_is_as_java_makes_it(#[case] values: &[f64], #[case] expected: &str) {
    assert_eq!(total(values.iter().copied()).to_string(), expected);
}
