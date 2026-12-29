use std::time::{Duration, Instant};

use rstest::rstest;

use super::{Pace, time_of};

#[rstest]
#[case::half_a_second(20 << 20, 40 << 20, Duration::from_millis(500))]
#[case::no_limit(20 << 20, 0, Duration::ZERO)]
#[case::nothing_to_send(0, 1, Duration::ZERO)]
fn bytes_take_their_time(#[case] bytes: usize, #[case] rate: u64, #[case] expected: Duration) {
    assert_eq!(time_of(bytes, rate), expected);
}

#[test]
fn each_waits_for_those_before_it() {
    let pace = Pace::default();
    let (now, second) = (Instant::now(), Duration::from_secs(1));
    assert_eq!(pace.next(now, 2 * second), Duration::ZERO);
    assert_eq!(pace.next(now, second), 2 * second);
    assert_eq!(pace.next(now + second, second), 2 * second);
    assert_eq!(pace.next(now + 9 * second, second), Duration::ZERO);
}

#[test]
fn the_second_one_waits() {
    let (pace, started) = (Pace::default(), Instant::now());
    pace.wait(100, 1_000);
    pace.wait(100, 1_000);
    assert!(started.elapsed() >= Duration::from_millis(100));
}
