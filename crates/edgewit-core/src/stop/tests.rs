//! When a search on this thread stops.

use std::time::Duration;

use super::{Pace, Signal, check, grace, late, listening, now, shown, within};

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
