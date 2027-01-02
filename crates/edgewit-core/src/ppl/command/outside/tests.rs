use edgewit_datasource::promql::Range;
use rstest::rstest;

use crate::ppl::{
    command::{Command, Own},
    parser::parse,
};

fn asked(call: &str) -> Result<Own, String> {
    let query = parse(&format!("source = prom.{call}")).unwrap();
    match query.commands.as_slice() {
        [Command::Outside(outside)] => outside.asked().map_err(|error| error.details),
        other => panic!("{other:?}"),
    }
}

#[rstest]
#[case::by_place("query_range('up', 1, 2, '14s')", "14s")]
#[case::a_step_in_seconds("query_range('up', 1, 2, 14)", "14")]
#[case::by_name("query_range(step='14', query='up', endtime=2, starttime=1)", "14")]
#[case::in_capitals("QUERY_RANGE(QUERY='up', STARTTIME=1, ENDTIME=2, STEP='1m')", "1m")]
fn a_range_has_four_arguments(#[case] call: &str, #[case] step: &str) {
    let range = Range {
        query: "up".to_owned(),
        start: 1,
        end: 2,
        step: step.to_owned(),
    };

    assert_eq!(asked(call), Ok(Own::Range(range)));
}

#[test]
fn exemplars_have_three() {
    let exemplars = Own::Exemplars {
        query: "up".to_owned(),
        start: 1,
        end: 2,
    };

    assert_eq!(asked("query_exemplars('up', 1, 2)"), Ok(exemplars));
}

#[rstest]
#[case::mixed(
    "query_range('up', starttime=1, endtime=2, step=3)",
    "Arguments should be either passed by name or position"
)]
#[case::too_few("query_range('up', 1)", "Missing arguments:[endtime,step]")]
#[case::not_named(
    "query_range(query='up', starttime=1, step=2)",
    "Missing arguments:[endtime]"
)]
#[case::too_many(
    "query_exemplars('up', 1, 2, 3)",
    "query_exemplars takes the arguments [query,starttime,endtime]"
)]
#[case::no_text("query_range(1, 1, 2, 3)", "[1] must be a text")]
#[case::no_time(
    "query_range('up', 'b', 2, 3)",
    "[\"b\"] must be a whole number of seconds"
)]
#[case::part_of_a_second(
    "query_range('up', 1, 2.5, 3)",
    "[2.5] must be a whole number of seconds"
)]
#[case::another("nope('a')", "unsupported function name: nope")]
fn other_calls_are_refused(#[case] call: &str, #[case] expected: &str) {
    assert_eq!(asked(call), Err(expected.to_owned()));
}
