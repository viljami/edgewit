use rstest::rstest;

use super::*;

/// The limits where the settings `changed` have other values than an empty text.
fn limits(changed: &[(&str, &str)]) -> Limits {
    read(|name| {
        let found = changed.iter().find(|(changed, _)| *changed == name);
        found.map_or_else(String::new, |(_, value)| (*value).to_owned())
    })
}

#[test]
fn values_that_cannot_be_read_are_the_defaults() {
    assert_eq!(limits(&[]), DEFAULT);
}

#[test]
fn each_setting_changes_its_limit() {
    let changed = [
        (ROWS, "0"),
        (SHOWS_LISTS, "false"),
        (JOIN_ROWS, "7"),
        (LISTED_ROWS, "6"),
        (VALUES, "8"),
        (MATCHES, "9"),
        (ALL_JOINS, "true"),
        (METHOD, "BRAIN"),
        (MODE, "aggregation"),
        (SAMPLES, "0"),
        (BUFFER, "50000"),
        (NUMBERED, "true"),
    ];

    let patterns = Patterns {
        is_brain: true,
        is_grouped: true,
        is_numbered: true,
        samples: 0,
        at_once: 50_000,
    };
    let expected = Limits {
        rows: 0,
        shows_lists: false,
        join_rows: Some(7),
        listed_rows: Some(6),
        values: Some(8),
        matches: 9,
        allows_all_joins: true,
        patterns,
    };
    assert_eq!(limits(&changed), expected);
}

#[rstest]
#[case::zero("0", None)]
#[case::less("-1", None)]
#[case::one("1", Some(1))]
fn zero_and_less_are_no_limit(#[case] value: &str, #[case] expected: Option<u64>) {
    let found = limits(&[(JOIN_ROWS, value), (VALUES, value)]);

    let values = found.values.map(|most| most as u64);
    assert_eq!((found.join_rows, values), (expected, expected));
}
