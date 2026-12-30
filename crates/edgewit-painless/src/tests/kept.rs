//! How much a script leaves, and how much the whole run took.

use std::cell::Cell;

use rstest::rstest;

use super::{context, params};
use crate::{
    Script,
    run::Limits,
    value::{Object, Value, weight},
};

/// The value that `script` gives, and how many bytes its run took.
fn left(script: &str) -> (Value, usize) {
    let taken = Cell::default();
    let limits = Limits {
        bytes: 100_000_000,
        stop: &|| Ok(()),
        help: &|_, _| Ok(Value::Null),
        taken: &taken,
    };
    let script = Script::new(script, &context()).unwrap();
    let value = script.run(vec![params()], &limits).unwrap();
    (value, taken.get())
}

/// What an object takes with nothing in it.
const OBJECT: usize = 16 + size_of::<Object>();

#[rstest]
#[case::number("1", 24)]
#[case::text("'abcd'", 24 + 16 + 4)]
#[case::list_with_room_for_four("[1, 2]", 24 + OBJECT + 4 * 24)]
#[case::map_of_parts("['ab': 1]", 24 + OBJECT + (24 + 16 + 2) + 24 + (4 * 56 - 2 * 24) + 16 * 24 + 4 * 8)]
#[case::builder("def b = new StringBuilder(); b.append('abc'); b", 24 + OBJECT + 8)]
#[case::the_same_twice("def l = [1]; [l, l]", 24 + OBJECT + 4 * 24 + OBJECT + 4 * 24)]
fn a_value_weighs_what_it_holds(#[case] script: &str, #[case] expected: usize) {
    assert_eq!(size_of::<Value>(), 24);
    assert_eq!(weight(&[left(script).0]).bytes, expected);
}

/// A list in the list, and what it is in, are full one by one.
#[rstest]
#[case::text("'abcd'", 0)]
#[case::list("[1, [1, 2, 3, 4, 5], 2]", 8 * 24)]
#[case::map("['a': 1]", 4 * 56)]
#[case::builder("def b = new StringBuilder(); b.append('abc'); [b]", 4 * 24)]
fn the_largest_place_that_can_grow(#[case] script: &str, #[case] expected: usize) {
    assert_eq!(weight(&[left(script).0]).largest, expected);
}

#[test]
fn a_run_tells_what_it_took() {
    let (small, large) = (
        left("[1]").1,
        left("def l = []; for (int i = 0; i < 1000; i++) l.add(i); l").1,
    );
    assert!(small < 1000, "{small}");
    assert!((24_000..200_000).contains(&large), "{large}");
}

#[rstest]
#[case::zoned(
    "ZonedDateTime.parse('2024-02-29T12:00:00.001+02:00')",
    Some(1_709_200_800_001)
)]
#[case::instant("Instant.ofEpochMilli(-5)", Some(-5))]
#[case::date("LocalDate.of(2024, 1, 1)", None)]
fn a_point_in_time_has_milliseconds(#[case] script: &str, #[case] expected: Option<i64>) {
    let Value::Object(object) = left(script).0 else {
        panic!("no object");
    };
    let crate::value::Object::Time(time) = &*object else {
        panic!("no time");
    };
    assert_eq!(time.millis(), expected);
}
