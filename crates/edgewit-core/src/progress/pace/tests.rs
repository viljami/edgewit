//! How long a job waits after a batch, and what a new rate does to that.

use std::{
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use rstest::rstest;

use super::{Pace, Rate};

#[rstest]
#[case::nothing(0.0)]
#[case::less(-2.0)]
#[case::no_number(f32::NAN)]
fn a_rate_is_more_than_nothing(#[case] rate: f32) {
    assert_eq!(Rate::new(rate), None);
}

#[rstest]
#[case::as_long_as_the_batch_should_take(20.0, 10, Duration::from_millis(500))]
#[case::unlimited(f32::INFINITY, 10, Duration::ZERO)]
#[case::no_documents(20.0, 0, Duration::ZERO)]
#[case::an_hour_at_most(0.000_1, 10, Duration::from_secs(3600))]
#[case::beyond_any_time(f32::MIN_POSITIVE, 10, Duration::from_secs(3600))]
fn a_batch_should_take(#[case] rate: f32, #[case] documents: usize, #[case] time: Duration) {
    assert_eq!(Rate::new(rate).unwrap().time_for(documents), time);
}

#[test]
fn no_limit_is_shown_as_minus_one() {
    let shown = [Rate::UNLIMITED, Rate(0.5)].map(|rate| rate.shown().to_string());
    assert_eq!(shown, ["-1", "0.5"]);
}

#[test]
fn parts_share_a_rate() {
    let rate = Rate::new(30.0).unwrap();
    assert_eq!(rate.shared_by(3), Rate::new(10.0).unwrap());
    assert_eq!(rate.shared_by(0), rate);
    assert_eq!(Rate::UNLIMITED.shared_by(3), Rate::UNLIMITED);
}

/// A job at `rate` that waits after ten documents, once the wait is under way.
fn waiting(rate: f32) -> (Arc<Pace>, thread::JoinHandle<()>) {
    let pace = Arc::new(Pace::default());
    pace.set(Rate::new(rate).unwrap());
    let job = Arc::clone(&pace);
    let job = thread::spawn(move || job.wait_after(10));
    let started = Instant::now();
    while pace.throttle().left.is_zero() {
        assert!(started.elapsed() < Duration::from_secs(30), "no wait");
        thread::yield_now();
    }
    (pace, job)
}

#[test]
fn a_wait_is_counted_once_it_is_over() {
    let (pace, job) = waiting(20.0);
    assert_eq!(pace.throttle().waited, Duration::ZERO);
    assert!(pace.throttle().left <= Duration::from_millis(500));
    job.join().unwrap();
    let after = pace.throttle();
    assert_eq!(after.waited, Duration::from_millis(500));
    assert_eq!(after.left, Duration::ZERO);
}

#[test]
fn a_slower_rate_counts_from_the_next_batch() {
    let (pace, job) = waiting(0.1);
    pace.set(Rate::new(0.01).unwrap());
    let slower = pace.throttle();
    assert_eq!(slower.rate, Rate::new(0.01).unwrap());
    assert!(slower.left <= Duration::from_secs(100), "{slower:?}");
    pace.set(Rate::UNLIMITED);
    job.join().unwrap();
}

#[test]
fn a_faster_rate_shortens_the_wait_in_proportion() {
    let (pace, job) = waiting(0.1);
    pace.set(Rate::new(1.0).unwrap());
    let left = pace.throttle().left;
    assert!(left <= Duration::from_secs(10), "{left:?}");
    assert!(left > Duration::from_secs(1), "{left:?}");
    pace.set(Rate::UNLIMITED);
    job.join().unwrap();
    let after = pace.throttle();
    assert_eq!(after.waited, Duration::ZERO);
    assert_eq!(after.rate, Rate::UNLIMITED);
}
