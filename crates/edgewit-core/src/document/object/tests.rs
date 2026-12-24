use rstest::rstest;
use serde_json::{Value, from_str};

use super::*;

#[rstest]
#[case::nothing("null")]
#[case::object(
    r#"{"b": [true, null, {"a": -1}], "a": {"a": 1.5, "b": "x\ny"}, "c": 18446744073709551615}"#
)]
#[case::one_name_in_two_objects(r#"[{"a": 1}, {"a": 2}]"#)]
fn other_values_read_as_ever(#[case] text: &str) {
    let Strict(read) = from_str(text).unwrap();
    assert_eq!(read, from_str::<Value>(text).unwrap());
}

#[rstest]
#[case::beside(r#"{"a": 1, "b": 2, "a": 1}"#, "a")]
#[case::deeper(r#"{"o": [{"p": {"q": 1, "q": 2}}]}"#, "q")]
#[case::escaped(r#"{"a": 1, "\u0061": 2}"#, "a")]
fn a_name_given_twice_is_refused(#[case] text: &str, #[case] name: &str) {
    let refused = from_str::<Strict>(text).err().unwrap().to_string();
    assert!(refused.starts_with(&twice(name)), "{refused}");
}
