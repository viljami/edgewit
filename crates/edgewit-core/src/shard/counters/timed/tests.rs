use std::time::Duration;

use super::{Timed, Times};

#[test]
fn work_is_current_until_it_is_over() {
    let timed = Timed::default();
    let one = timed.begin();
    let other = timed.begin();
    assert_eq!((timed.times().current, timed.times().total), (2, 0));
    drop(one);
    assert_eq!((timed.times().current, timed.times().total), (1, 1));
    drop(other);
    assert_eq!((timed.times().current, timed.times().total), (0, 2));
}

#[test]
fn short_times_add_up_to_whole_milliseconds() {
    let timed = Timed::default();
    for _ in 0..4 {
        timed.add(1, Duration::from_micros(600));
    }
    timed.open();
    timed.close(Duration::from_millis(3));
    let expected = Times {
        current: 0,
        total: 5,
        millis: 5,
    };
    assert_eq!(timed.times(), expected);
}
