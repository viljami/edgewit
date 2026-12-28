use std::time::Duration;

use super::resume;

#[tokio::test]
async fn a_panic_goes_on() {
    let failed = tokio::task::spawn_blocking(|| panic!("the disk is on fire"));
    let failed = failed.await.unwrap_err();

    let resumed = tokio::spawn(async { resume(failed).await });

    let panic = resumed.await.unwrap_err().into_panic();
    assert_eq!(panic.downcast_ref::<&str>(), Some(&"the disk is on fire"));
}

/// As when the runtime shuts down between two rounds of a scheduler.
#[tokio::test]
async fn a_part_that_was_cancelled_is_no_panic() {
    let cancelled = tokio::spawn(std::future::pending::<()>());
    cancelled.abort();
    let cancelled = cancelled.await.unwrap_err();

    let resumed = tokio::time::timeout(Duration::from_millis(50), resume(cancelled));

    assert!(resumed.await.is_err(), "it waits to be dropped");
}
