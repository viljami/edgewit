use std::time::{Duration, Instant};

use rstest::rstest;

use super::View;

/// A run stops at the first of its limits: the documents, their bytes, and the time.
#[rstest]
#[case::room_for_more(1, 1, 60, false)]
#[case::enough_documents(0, 1, 60, true)]
#[case::enough_bytes(1, 0, 60, true)]
#[case::enough_time(1, 1, 0, true)]
fn a_run_is_full_at_any_limit(
    #[case] documents: usize,
    #[case] bytes: usize,
    #[case] seconds: u64,
    #[case] is_full: bool,
) {
    let view = View {
        seen: Vec::new(),
        documents,
        bytes,
        until: Instant::now() + Duration::from_secs(seconds),
    };
    assert_eq!(view.is_full(), is_full);
}
