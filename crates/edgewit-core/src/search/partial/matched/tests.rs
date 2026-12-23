use rstest::rstest;

use super::Matched;

/// A count travels as the plain number an older node sends, so either side may be the older one.
#[rstest]
#[case::nothing(0, false)]
#[case::some(300, false)]
#[case::stopped(300, true)]
#[case::stopped_at_nothing(0, true)]
fn travels_as_one_number(#[case] count: u64, #[case] stopped: bool) {
    let sent = serde_json::to_value(Matched { count, stopped }).unwrap();
    assert_eq!(
        serde_json::from_value::<Matched>(sent.clone()).unwrap(),
        Matched { count, stopped }
    );
    if !stopped {
        assert_eq!(sent, count);
    }
}
