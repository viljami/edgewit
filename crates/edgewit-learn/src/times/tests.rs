use rstest::rstest;
use serde_json::{Value, json};

use super::Times;
use crate::frame::Frame;

fn times() -> Times {
    Times {
        field: "t".to_owned(),
        format: String::new(),
        zone: String::new(),
    }
}

fn frame(time: &Value) -> Frame {
    Frame::of_documents(&[json!({"t": time, "v": 1.5})]).unwrap()
}

#[rstest]
#[case::text(json!("12"), 12)]
#[case::whole(json!(5_000_000_000_i64), 5_000_000_000)]
fn a_time_is_read(#[case] time: Value, #[case] expected: i64) {
    let mut frame = frame(&time);
    times().read(&mut frame, |text| text.parse().ok()).unwrap();
    let (times, rest) = times().take(&frame).unwrap();
    assert_eq!(times, [expected]);
    assert_eq!(rest.columns, [("v".to_owned(), "DOUBLE")]);
    assert_eq!(frame.columns[0].1, "LONG");
}

#[test]
fn a_text_that_is_no_time_is_refused() {
    let fault = times().read(&mut frame(&json!("x")), |_| None).unwrap_err();
    assert_eq!(
        (fault.status, fault.kind),
        (500, "m_l_validation_exception")
    );
    assert_eq!(fault.reason, "Failed to parse timestamp x");
}

#[rstest]
#[case::small(json!(5), "INTEGER")]
#[case::part(json!(5.5), "DOUBLE")]
#[case::flag(json!(true), "BOOLEAN")]
fn a_time_is_a_long_number(#[case] time: Value, #[case] kind: &str) {
    let mut frame = frame(&time);
    times().read(&mut frame, |_| None).unwrap();
    let fault = times().take(&frame).unwrap_err();
    let expected =
        format!("Wrong data type of time field. Should use LONG or STRING, but got {kind}");
    assert_eq!(fault.reason, expected);
}

#[test]
fn rows_without_the_field_stay_as_they_are() {
    let mut frame = Frame::of_documents(&[json!({"v": "x"})]).unwrap();
    let before = frame.clone();
    times().read(&mut frame, |_| None).unwrap();
    assert_eq!(frame, before);
}
