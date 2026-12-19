//! Counters and the stop request.

use super::{Progress, Status};

#[test]
fn counters_and_the_stop_request_are_shared() {
    let progress = Progress::default();
    let status = Status {
        total: 3,
        deleted: 2,
        batches: 1,
        ..Status::default()
    };

    progress.set(status);
    assert!(!progress.is_cancelled());
    progress.cancel();

    assert_eq!(progress.status(), status);
    assert!(progress.is_cancelled());
}
