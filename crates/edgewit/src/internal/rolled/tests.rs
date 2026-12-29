use std::time::Duration;

use edgewit_core::alias::Alias;
use rstest::rstest;

use super::*;

const DAY: u64 = 86_400_000;

const ROLLING: Rolling = Rolling {
    enabled: true,
    most: 1000,
    oldest: Duration::from_secs(1),
    every: Duration::from_secs(2),
    kept: Duration::from_millis(60 * DAY),
};

/// The indices `a`, `b` and `c` were made on the days 10, 40 and 70; the last has the alias in most cases.
#[rstest]
#[case::not_old_yet(Since::Made, 70, true, true, &[])]
#[case::by_its_own_age(Since::Made, 71, true, true, &["h-a"])]
#[case::by_the_age_of_the_next(Since::Next, 100, true, true, &[])]
#[case::when_the_next_is_old(Since::Next, 101, true, true, &["h-a"])]
#[case::the_newest_stays(Since::Made, 900, true, true, &["h-a", "h-b"])]
#[case::the_newest_stays_after_the_next(Since::Next, 900, true, true, &["h-a", "h-b"])]
#[case::without_an_alias(Since::Made, 900, true, false, &["h-a", "h-b", "h-c"])]
#[case::before_there_was_an_alias(Since::Next, 900, true, false, &["h-a", "h-b"])]
#[case::without_a_history_the_newest_goes_too(Since::Next, 131, false, true, &["h-a", "h-b", "h-c"])]
#[case::also_the_newest_once_it_is_old(Since::Next, 130, false, true, &["h-a"])]
fn an_index_goes_when_it_is_old(
    #[case] since: Since,
    #[case] today: u64,
    #[case] enabled: bool,
    #[case] has_alias: bool,
    #[case] expected: &[&str],
) {
    let family = Family {
        write: "h-write",
        prefix: "h-",
        since,
    };
    let made = [("h-c", 70), ("other", 1), ("h-a", 10), ("h-b", 40)];
    let mut indices = made.map(|(name, day)| IndexMeta {
        creation_date: day * DAY,
        ..IndexMeta::new(name).unwrap()
    });
    if has_alias {
        let alias = [("h-write".to_owned(), Alias::default())];
        indices[0].aliases = alias.into();
    }
    let rolling = Rolling { enabled, ..ROLLING };
    let now = i64::try_from(today * DAY).unwrap();
    assert_eq!(family.old(&indices, &rolling, now), expected);
}

#[test]
fn it_is_looked_at_as_often_as_asked() {
    let mut looked = Looked::default();
    let due = [0, 1999, 2000, 3999, 4000].map(|now| looked.is_due(&ROLLING, now));
    assert_eq!(due, [true, false, true, false, true]);
}
