use std::time::Duration;

use rstest::rstest;

use super::{DEFAULT, Kind, Limits, check_order};

/// The settings' defaults, but for `given`.
fn values(given: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> String {
    move |name| {
        let given = given.iter().find(|(known, _)| *known == name);
        given.map_or_else(
            || crate::cluster_settings::Store::default().value(name),
            |(_, value)| (*value).to_owned(),
        )
    }
}

#[test]
fn the_defaults_are_those_of_the_settings() {
    assert_eq!(Limits::of(values(&[])), DEFAULT);
}

#[rstest]
#[case::a_day(Kind::Scroll, 86_400_000, None)]
#[case::longer(
    Kind::Scroll,
    86_401_000,
    Some(("1d", "1d", "search.max_keep_alive"))
)]
#[case::the_setting(Kind::Pit, 60_000, None)]
#[case::longer_than_the_setting(
    Kind::Pit,
    90_000,
    Some(("1.5m", "1m", "point_in_time.max_keep_alive"))
)]
fn a_context_lives_as_long_as_its_setting_allows(
    #[case] kind: Kind,
    #[case] asked: u64,
    #[case] refused: Option<(&str, &str, &str)>,
) {
    let limits = Limits::of(values(&[("point_in_time.max_keep_alive", "1m")]));
    let found = limits.check_keep_alive(kind, Duration::from_millis(asked));
    let expected = refused.map(|(asked, most, setting)| {
        format!(
            "Keep alive for request ({asked}) is too large. It must be less than ({most}). This limit can be set by \
             changing the [{setting}] cluster level setting."
        )
    });
    assert_eq!(found.err().map(|error| error.reason.clone()), expected);
}

#[test]
fn as_many_contexts_are_open_as_their_setting_allows() {
    let limits = Limits::of(values(&[
        ("search.max_open_scroll_context", "2"),
        ("search.max_open_pit_context", "0"),
    ]));
    assert!(limits.check_open(Kind::Scroll, 1).is_ok());
    assert!(limits.check_open(Kind::Scroll, 2).is_err());
    assert!(limits.check_open(Kind::Pit, 0).is_err());
}

#[rstest]
#[case::the_defaults(&[], None)]
#[case::equal(&[("search.max_keep_alive", "5m"), ("point_in_time.max_keep_alive", "300s")], None)]
#[case::a_scroll(&[("search.max_keep_alive", "4m")], Some("max keep alive [search.max_keep_alive], was (5m > 4m)"))]
#[case::a_point_in_time(
    &[("point_in_time.max_keep_alive", "0")],
    Some("max keep alive for PIT [point_in_time.max_keep_alive], was (5m > 0s)")
)]
#[case::the_default(
    &[("search.default_keep_alive", "2d")],
    Some("max keep alive [search.max_keep_alive], was (2d > 1d)")
)]
fn the_default_keep_alive_is_no_longer_than_the_longest(
    #[case] given: &'static [(&'static str, &'static str)],
    #[case] refused: Option<&str>,
) {
    let expected = refused.map(|refused| {
        format!("Default keep alive setting for request [search.default_keep_alive] should be smaller than {refused}")
    });
    assert_eq!(
        check_order(values(given))
            .err()
            .map(|error| error.reason().to_owned()),
        expected
    );
}
