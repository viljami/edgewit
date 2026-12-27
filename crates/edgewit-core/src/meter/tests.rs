use std::time::Instant;

use super::*;
use crate::{
    breaker::{Charge, grew},
    stop,
};

/// Uses the processor for a while.
fn work() {
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(20) {
        std::hint::black_box(stop::now());
    }
}

#[test]
fn a_search_shows_its_cost_while_it_runs() {
    let meter = Arc::new(Meter::default());
    measured(Arc::clone(&meter), || {
        work();
        let so_far = meter.cpu();
        assert!(so_far > Duration::ZERO);
        let charge = Charge::new();
        grew(1000);
        assert_eq!(charge.check("a"), Ok(()));
        assert_eq!(meter.bytes(), 1000);
        work();
        note(0);
        assert!(meter.cpu() > so_far);
    });
    let whole = (meter.cpu(), meter.bytes());
    work();
    note(5);
    assert_eq!((meter.cpu(), meter.bytes()), whole, "it is done");
}

#[test]
fn a_search_costs_what_it_did_after_its_last_note() {
    let meter = Arc::new(Meter::default());
    measured(Arc::clone(&meter), || {
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(20) {
            std::hint::spin_loop();
        }
    });
    assert!(meter.cpu() > Duration::ZERO);
}

#[test]
fn a_search_inside_another_has_its_own_meter() {
    let (outer, inner) = (Arc::new(Meter::default()), Arc::new(Meter::default()));
    measured(Arc::clone(&outer), || {
        note(1);
        measured(Arc::clone(&inner), || note(10));
        note(2);
    });
    assert_eq!((outer.bytes(), inner.bytes()), (3, 10));
}

#[test]
fn a_search_knows_what_it_cost_so_far() {
    assert_eq!(so_far(), (0, 0), "no search runs");
    measured(Arc::default(), || {
        let before = so_far();
        note(5);
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(20) {
            std::hint::spin_loop();
        }
        let after = so_far();
        assert_eq!((before.1, after.1), (0, 5));
        assert!(after.0 > before.0, "{before:?} {after:?}");
    });
}
