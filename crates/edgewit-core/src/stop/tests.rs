//! When a search on this thread stops.

use std::time::Duration;

use super::{Pace, Signal, check, fail, grace, late, listening, now, shown, within};
use crate::error::{ErrorKind, IndexError};

fn error(reason: &str) -> IndexError {
    IndexError::of(ErrorKind::Exception, reason.to_owned())
}

#[test]
fn a_search_without_a_timeout_never_stops() {
    let ((), stopped) = within(None, || assert!(!now() && !shown()));
    assert!(!stopped);
    let ((), stopped) = within(Some(Duration::MAX), || assert!(!now()));
    assert!(!stopped);
}

#[test]
fn a_late_search_still_has_time_to_show_what_it_found() {
    let ((), stopped) = within(Some(Duration::ZERO), || {
        assert!(!late(), "nothing asked yet");
        assert!(now());
        assert!(late());
        assert!(!shown());
    });
    assert!(stopped);
    assert!(!late(), "the next search on this thread starts afresh");
}

#[test]
fn a_search_inside_a_late_one_has_the_time_left_to_show_its_result() {
    within(Some(Duration::ZERO), || {
        assert!(now());
        let ((), stopped) = within(None, || assert!(!now()));
        assert!(!stopped);
        assert!(late(), "the outer search is still late");
    });
}

#[test]
fn a_search_stops_with_the_one_it_is_inside() {
    let ((), outer) = within(Some(Duration::ZERO), || {
        let ((), inner) = within(Some(Duration::from_secs(60)), || assert!(now()));
        assert!(inner);
    });
    assert!(outer, "its answer is short too");
}

#[test]
fn a_search_that_stopped_itself_leaves_the_thread_as_it_was() {
    let ((), stopped) = within(Some(Duration::ZERO), || assert!(now()));
    assert!(stopped);
    let ((), next) = within(None, || assert!(!late()));
    assert!(!next);
}

#[test]
fn a_search_nobody_waits_for_stops_and_says_so() {
    let signal = Signal::default();
    listening(&signal, || {
        assert!(check().is_ok());
        signal.stop();
        assert!(now() && shown());
        let error = check().unwrap_err();
        assert_eq!(error.kind.as_str(), "task_cancelled_exception");
    });
    assert!(check().is_ok(), "the thread's next search has its own");
}

#[test]
fn a_loop_asks_once_in_a_while() {
    within(Some(Duration::ZERO), || {
        let mut pace = Pace::default();
        for _ in 1..Pace::STEPS {
            assert!(!pace.late());
        }
        assert!(pace.late());
        assert!(pace.late(), "and at every step from then on");
    });
}

#[test]
fn a_loop_that_shows_asks_once_in_a_while() {
    let signal = Signal::default();
    signal.stop();
    listening(&signal, || {
        let mut pace = Pace::default();
        let steps = (0..10_000).take_while(|_| !pace.shown()).count();
        assert_eq!(steps + 1, usize::try_from(Pace::STEPS).unwrap());
    });
}

#[test]
fn showing_gets_half_the_timeout_and_half_a_second_at_least() {
    assert_eq!(grace(Duration::from_secs(10)), Duration::from_secs(5));
    assert_eq!(grace(Duration::ZERO), Duration::from_millis(500));
}

#[test]
fn a_failed_search_takes_no_more_documents_and_says_the_first_reason() {
    let ((), stopped) = within(None, || {
        fail(error("first"));
        fail(error("second"));
        assert!(late());
        assert_eq!(check().unwrap_err().reason, "first");
        assert!(!late(), "it was told: the next search goes on");
        check().unwrap();
    });
    assert!(!stopped);
}

#[test]
fn a_late_search_that_failed_is_still_late() {
    within(Some(Duration::ZERO), || {
        assert!(now());
        fail(error("no value"));
        assert_eq!(check().unwrap_err().reason, "no value");
        assert!(late());
    });
}

#[test]
fn a_failure_nobody_read_reaches_the_search_outside() {
    within(Some(Duration::from_secs(60)), || {
        within(None, || fail(error("inside")));
        assert!(late(), "its answer cannot be right");
        assert_eq!(check().unwrap_err().reason, "inside");
        assert!(!late());
    });
    within(Some(Duration::ZERO), || {
        assert!(now());
        within(None, || fail(error("inside")));
        assert_eq!(check().unwrap_err().reason, "inside");
        assert!(late(), "it was late before");
    });
    check().unwrap();
}

#[test]
fn a_failure_outside_stays_the_first() {
    within(Some(Duration::from_secs(60)), || {
        fail(error("outside"));
        within(None, || {
            assert!(!late(), "a search of its own");
            fail(error("inside"));
        });
        assert_eq!(check().unwrap_err().reason, "outside");
        check().unwrap();
    });
}

#[test]
fn an_inner_search_stops_alone_and_with_the_one_around_it() {
    let outer = Signal::default();
    listening(&outer, || {
        let (one, other) = (Signal::inner(), Signal::inner());
        one.stop();
        assert!(listening(&one, now));
        assert!(!listening(&other, now));
        assert!(!now(), "the others go on");
        outer.stop();
        assert!(listening(&other, now));
        assert!(!other.is_stopped());
    });
    assert!(one_is_new());
}

/// Whether an inner signal of a thread that nobody stopped goes on.
fn one_is_new() -> bool {
    !listening(&Signal::inner(), now)
}
