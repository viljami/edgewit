use rstest::rstest;
use serde_json::json;

use crate::ppl::{
    command::{Command, Outside},
    parser::parse,
};

#[rstest]
#[case::alone("source = prom.query_range('up', 1)", 0)]
#[case::searched("search source=prom.query_range('up', 1) | head 2", 1)]
#[case::in_backticks("source = `prom`.`query_range`('up', 1) | fields a | head 2", 2)]
fn a_function_of_a_source_starts_a_query(#[case] query: &str, #[case] after: usize) {
    let read = parse(query).unwrap();

    let outside = Outside {
        source: "prom".to_owned(),
        function: "query_range".to_owned(),
        arguments: vec![(None, json!("up")), (None, json!(1))],
    };
    assert_eq!(read.index, "");
    assert_eq!(read.commands[0], Command::Outside(outside));
    assert_eq!(read.commands.len(), after + 1);
}

#[test]
fn a_metric_is_read_as_an_index() {
    let read = parse("source = prom.up").unwrap();

    assert_eq!(read.index, "prom.up");
    assert_eq!(read.commands, []);
}

#[rstest]
#[case::not_closed("source = prom.query_range('up'")]
#[case::nothing_given("source = prom.query_range()")]
#[case::a_field("source = prom.query_range(up)")]
#[case::no_value("source = prom.query_range(query=)")]
#[case::words_after("source = prom.query_range('up', 1) job = 'a'")]
fn a_call_that_is_none_is_refused(#[case] query: &str) {
    assert_eq!(parse(query).unwrap_err().status, 400);
}
