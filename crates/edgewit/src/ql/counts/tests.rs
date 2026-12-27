use axum::http::StatusCode;

use super::{Counts, INTERVAL_MILLIS};

/// The four counts at `now`: all statements so far, then those of the last whole interval.
fn at(counts: &Counts, now: u64) -> [u64; 4] {
    counts.at(now).map(|(_, count)| count)
}

#[test]
fn statements_show_as_recent_once_their_interval_is_over() {
    let counts = Counts::default();
    let begin = 10 * INTERVAL_MILLIS;
    for (status, after) in [
        (StatusCode::OK, 0),
        (StatusCode::BAD_REQUEST, 1),
        (StatusCode::NOT_FOUND, 2),
        (StatusCode::INTERNAL_SERVER_ERROR, INTERVAL_MILLIS - 1),
    ] {
        counts.add(status, begin + after);
    }

    assert_eq!(at(&counts, begin + INTERVAL_MILLIS - 1), [4, 0, 0, 0]);
    assert_eq!(at(&counts, begin + INTERVAL_MILLIS), [4, 4, 2, 1]);
    assert_eq!(at(&counts, begin + 2 * INTERVAL_MILLIS), [4, 0, 0, 0]);
}

#[test]
fn a_new_statement_keeps_the_count_of_the_interval_before() {
    let counts = Counts::default();
    counts.add(StatusCode::OK, INTERVAL_MILLIS);
    counts.add(StatusCode::OK, INTERVAL_MILLIS);
    counts.add(StatusCode::OK, 2 * INTERVAL_MILLIS);

    assert_eq!(at(&counts, 2 * INTERVAL_MILLIS), [3, 2, 0, 0]);
    assert_eq!(at(&counts, 3 * INTERVAL_MILLIS), [3, 1, 0, 0]);
}
