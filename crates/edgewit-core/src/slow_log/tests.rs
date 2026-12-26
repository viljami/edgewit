use std::time::Duration;

use rstest::rstest;
use serde_json::{Value, json};
use tracing::Level;

use super::{Line, compact, one_line, took_text, writes::SlowWrites};
use crate::{
    engine::index_from,
    settings::slow_logs::Phase,
    wal::{Op, Record},
};

#[rstest]
#[case::spaces("{ \"a\" : [ 1,\n\t2 ] }", r#"{"a":[1,2]}"#)]
#[case::in_a_text(r#"{ "a b" : "c  d" }"#, r#"{"a b":"c  d"}"#)]
#[case::escaped_quote(
    r#"{ "a" : "say \" x \" y" , "b" : 1 }"#,
    r#"{"a":"say \" x \" y","b":1}"#
)]
#[case::escaped_backslash(r#"{ "a" : "\\" , "b" : 1 }"#, r#"{"a":"\\","b":1}"#)]
#[case::nothing("", "")]
fn json_loses_the_spaces_between_its_parts(#[case] text: &str, #[case] expected: &str) {
    assert_eq!(compact(text), expected);
}

/// An id cannot make a line that looks like another one of the log.
#[test]
fn a_line_stays_one_line() {
    assert_eq!(one_line("a\nb\r\u{1b}[31mä"), r"a\nb\r\u{1b}[31mä");
}

#[rstest]
#[case(Duration::from_micros(1500), "took[1.5ms], took_millis[1]")]
#[case(Duration::from_nanos(999), "took[999nanos], took_millis[0]")]
#[case(Duration::from_secs(61), "took[1m], took_millis[61000]")]
fn times_read_as_in_opensearch(#[case] took: Duration, #[case] expected: &str) {
    assert_eq!(took_text(took), expected);
}

fn record(op: Op, routing: Option<&str>) -> Record {
    Record {
        seq_no: 0,
        op,
        id: "7".to_owned(),
        version: 1,
        source: (op == Op::Index).then(|| r#"{ "a" : "ä bc" }"#.to_owned()),
        routing: routing.map(str::to_owned),
    }
}

/// The line for writing `record` in 5 ms to an index with the slow log `given`.
fn line(given: &Value, record: &Record) -> Option<Line> {
    let body = json!({"settings": {"index.indexing.slowlog": given}}).to_string();
    let mut meta = index_from("logs", body.as_bytes()).unwrap();
    "u1".clone_into(&mut meta.uuid);
    SlowWrites::of(&meta)?.line(record, Duration::from_millis(5))
}

#[rstest]
#[case::reformatted(json!({}), None, r#"routing[], source[{"a":"ä bc"}]"#)]
#[case::routed(json!({}), Some("r"), r#"routing[r], source[{"a":"ä bc"}]"#)]
#[case::as_given(json!({"reformat": false}), None, r#"routing[], source[{ "a" : "ä bc" }]"#)]
#[case::cut(json!({"source": 7}), None, r#"routing[], source[{"a":"ä]"#)]
#[case::cut_after_a_space(json!({"source": 8}), None, r#"routing[], source[{"a":"ä]"#)]
#[case::without_source(json!({"source": false}), None, "routing[]")]
fn a_slow_write(#[case] mut given: Value, #[case] routing: Option<&str>, #[case] rest: &str) {
    given["threshold.index.info"] = "1ms".into();
    let expected = format!("[logs/u1] took[5ms], took_millis[5], id[7], {rest}");
    assert_eq!(
        line(&given, &record(Op::Index, routing)),
        Some(Line::new(Phase::Index, Level::INFO, &expected))
    );
}

#[test]
fn a_fast_write_and_a_delete_have_no_line() {
    let index = record(Op::Index, None);
    assert_eq!(line(&json!({"threshold.index.info": "5ms"}), &index), None);
    assert_eq!(line(&json!({"source": 7}), &index), None);
    let delete = record(Op::Delete, None);
    assert_eq!(line(&json!({"threshold.index.info": "0"}), &delete), None);
}
