use std::time::Duration;

use rstest::rstest;
use serde_json::{Value, json};
use tracing::Level;

use super::{Phase, SourceShown};
use crate::settings::IndexSettings;

fn settings(given: &Value) -> IndexSettings {
    IndexSettings::parse(given).unwrap()
}

/// The level at which a search that took `ms` is logged.
fn level(given: &Value, phase: Phase, ms: u64) -> Option<Level> {
    settings(given)
        .slow_log(phase)?
        .level(Duration::from_millis(ms))
}

#[rstest]
#[case::nothing_given(json!({}), 1_000_000, None)]
#[case::off(json!({"search.slowlog.threshold.query.warn": "-1"}), 1_000_000, None)]
#[case::just_as_long(json!({"search.slowlog.threshold.query.warn": "10ms"}), 10, None)]
#[case::longer(json!({"search.slowlog.threshold.query.warn": "10ms"}), 11, Some(Level::WARN))]
#[case::everything(json!({"search.slowlog.threshold.query.trace": "0"}), 1, Some(Level::TRACE))]
#[case::the_highest_level_passed(
    json!({"search.slowlog.threshold.query": {"trace": "1ms", "debug": "2ms", "info": "20ms", "warn": "1s"}}),
    11,
    Some(Level::DEBUG)
)]
#[case::the_highest_level_even_when_it_starts_later(
    json!({"search.slowlog.threshold.query": {"info": "20ms", "warn": "5ms"}}),
    50,
    Some(Level::WARN)
)]
#[case::other_phases(
    json!({"search.slowlog.threshold.fetch.info": "0", "indexing.slowlog.threshold.index.info": "0"}),
    11,
    None
)]
#[case::down_to_the_level(
    json!({"search.slowlog.level": "Info", "search.slowlog.threshold.query.info": "0"}),
    11,
    Some(Level::INFO)
)]
#[case::below_the_level(
    json!({"search.slowlog.level": "Info", "search.slowlog.threshold.query.debug": "0"}),
    11,
    None
)]
fn when_a_query_is_logged(#[case] given: Value, #[case] ms: u64, #[case] expected: Option<Level>) {
    assert_eq!(level(&given, Phase::Query, ms), expected);
}

#[test]
fn each_phase_has_its_thresholds_and_each_log_its_level() {
    let given = json!({
        "search.slowlog.level": "WARN",
        "search.slowlog.threshold.fetch": {"warn": "1s", "info": "1ms"},
        "indexing.slowlog.level": "DEBUG",
        "indexing.slowlog.threshold.index": {"debug": "1ms", "trace": "0"},
    });
    assert_eq!(level(&given, Phase::Fetch, 2000), Some(Level::WARN));
    assert_eq!(level(&given, Phase::Fetch, 500), None);
    assert_eq!(level(&given, Phase::Index, 2), Some(Level::DEBUG));
    assert_eq!(level(&given, Phase::Index, 1), None);
}

#[rstest]
#[case::nothing_given(json!({}), true, 1000)]
#[case::as_given(json!({"reformat": false}), false, 1000)]
#[case::said_to_be_reformatted(json!({"reformat": "true", "source": "7"}), true, 7)]
#[case::whole(json!({"source": true}), true, usize::MAX)]
#[case::not_shown(json!({"source": false}), true, 0)]
#[case::empty(json!({"source": ""}), true, 0)]
#[case::below_zero(json!({"source": -5}), true, 0)]
fn how_a_source_is_shown(#[case] given: Value, #[case] reformatted: bool, #[case] length: usize) {
    let shown = settings(&json!({"indexing.slowlog": given})).slow_log_source();
    let expected = SourceShown {
        reformatted,
        length,
    };
    assert_eq!(shown, expected);
}
