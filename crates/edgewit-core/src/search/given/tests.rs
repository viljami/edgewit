use rstest::rstest;

use super::{flag, float, int};
use crate::json_tree;

/// The ends of an `int`, as a number and as a text.
#[rstest]
#[case::least("-2147483648", Ok(i32::MIN))]
#[case::most("2147483647", Ok(i32::MAX))]
#[case::most_as_text("\"2147483647\"", Ok(i32::MAX))]
#[case::above(
    "2147483648",
    Err("Numeric value (2147483648) out of range of `int` (-2147483648 - 2147483647)")
)]
#[case::above_as_text(
    "\"2147483648\"",
    Err("Value [2147483648] is out of range for an integer")
)]
#[case::no_number("\"NaN\"", Ok(0))]
fn an_int(#[case] body: &str, #[case] expected: Result<i32, &str>) {
    let read = int(&json_tree::parse(body).unwrap());
    let read = read.map_err(|error| error.reason.clone());
    assert_eq!(read, expected.map_err(str::to_owned));
}

/// What was read tells the parser around it where it was.
#[rstest]
#[case::int(int(&json_tree::parse("  true").unwrap()).map(drop))]
#[case::float(float(&json_tree::parse("  true").unwrap()).map(drop))]
#[case::flag(flag(&json_tree::parse("  1").unwrap()).map(drop))]
fn an_error_has_a_place(#[case] read: Result<(), crate::error::IndexError>) {
    let place = read.unwrap_err().place().unwrap();
    assert_eq!((place.line, place.col), (1, 3));
}
