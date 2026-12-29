use std::time::Duration;

use edgewit_core::rolling::{Names, Rolling};
use rstest::rstest;

use super::{
    super::histories::{ALERTS, COMMENTS, DEFAULT, FINDINGS},
    Limits, with,
};

/// The settings of a history change that one, and none of the other two.
#[rstest]
#[case::alerts(&ALERTS, |limits: Limits| [limits.alerts, limits.findings, limits.comments])]
#[case::findings(&FINDINGS, |limits: Limits| [limits.findings, limits.comments, limits.alerts])]
#[case::comments(&COMMENTS, |limits: Limits| [limits.comments, limits.alerts, limits.findings])]
fn each_history_has_its_own_settings(
    #[case] names: &Names,
    #[case] histories: fn(Limits) -> [Rolling; 3],
) {
    let minute = Duration::from_secs(60);
    let mut expected = vec![
        (names.most, "7", Rolling { most: 7, ..DEFAULT }),
        (
            names.oldest,
            "1m",
            Rolling {
                oldest: minute,
                ..DEFAULT
            },
        ),
        (
            names.every,
            "1m",
            Rolling {
                every: minute,
                ..DEFAULT
            },
        ),
        (
            names.kept,
            "1m",
            Rolling {
                kept: minute,
                ..DEFAULT
            },
        ),
    ];
    if let Some(enabled) = names.enabled {
        let off = Rolling {
            enabled: false,
            ..DEFAULT
        };
        expected.push((enabled, "false", off));
    }
    for (name, value, changed) in expected {
        let [this, others @ ..] = histories(with(name, value));
        assert_eq!((this, others), (changed, [DEFAULT; 2]), "{name}");
    }
}
