use rstest::rstest;

use super::*;

const NAMES: Names = Names {
    enabled: Some("enabled"),
    most: "most",
    oldest: "oldest",
    every: "every",
    kept: "kept",
};

const DEFAULT: Rolling = Rolling {
    enabled: true,
    most: 5,
    oldest: Duration::from_secs(1),
    every: Duration::from_secs(2),
    kept: Duration::from_secs(3),
};

#[rstest]
#[case::nothing("", "", DEFAULT)]
#[case::off("enabled", "false", Rolling { enabled: false, ..DEFAULT })]
#[case::most("most", "7", Rolling { most: 7, ..DEFAULT })]
#[case::every_index_is_full("most", "-1", Rolling { most: 0, ..DEFAULT })]
#[case::no_number("most", "x", DEFAULT)]
#[case::oldest("oldest", "1m", Rolling { oldest: Duration::from_secs(60), ..DEFAULT })]
#[case::every("every", "1m", Rolling { every: Duration::from_secs(60), ..DEFAULT })]
#[case::kept("kept", "1m", Rolling { kept: Duration::from_secs(60), ..DEFAULT })]
fn a_setting_changes_one_thing(#[case] name: &str, #[case] value: &str, #[case] expected: Rolling) {
    let of = |asked: &str| if asked == name { value } else { "" }.to_owned();
    assert_eq!(Rolling::of(&NAMES, &DEFAULT, of), expected);
}

#[test]
fn what_has_no_switch_is_always_rolled_over() {
    let names = Names {
        enabled: None,
        ..NAMES
    };
    assert_eq!(
        Rolling::of(&names, &DEFAULT, |_| "false".to_owned()),
        DEFAULT
    );
}
