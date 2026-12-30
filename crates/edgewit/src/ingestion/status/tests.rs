use rstest::rstest;

use super::*;

fn counts() -> Counts {
    Counts {
        processed: 1,
        invalid: 2,
        conflicts: 3,
        failed: 4,
        dropped: 5,
        polled: 6,
        consumer_errors: 7,
        unreadable: 8,
        unreadable_dropped: 9,
        pipeline_runs: 10,
        pipeline_millis: 11,
        pipeline_failed: 12,
        pipeline_dropped: 13,
    }
}

#[test]
fn stats_add_up() {
    let status = Status::default();
    status.count(&counts());
    status.count(&counts());
    assert_eq!(
        status.stats(0),
        json!({
            "message_processor_stats": {
                "total_processed_count": 2,
                "total_invalid_message_count": 4,
                "total_version_conflicts_count": 6,
                "total_failed_count": 8,
                "total_failures_dropped_count": 10,
                "total_processor_thread_interrupt_count": 0,
            },
            "consumer_stats": {
                "total_polled_count": 12,
                "total_consumer_error_count": 14,
                "total_poller_message_failure_count": 16,
                "total_poller_message_dropped_count": 18,
                "total_duplicate_message_skipped_count": 0,
                "lag_in_millis": 0,
                "pointer_based_lag": -1,
            },
            "pipeline_stats": {
                "total_execution_count": 20,
                "total_execution_time_in_millis": 22,
                "total_failed_count": 24,
                "total_dropped_count": 26,
            },
        })
    );
}

#[rstest]
#[case::behind(Poller::Processing, 10, 500, (3, 400))]
#[case::caught_up(Poller::Polling, 7, 500, (0, 0))]
#[case::beyond_the_end(Poller::Polling, 6, 500, (0, 0))]
#[case::paused(Poller::Paused, 10, 500, (3, 0))]
#[case::clock_behind(Poller::Polling, 10, 50, (3, 0))]
fn lag(#[case] poller: Poller, #[case] end: i64, #[case] now: i64, #[case] expected: (i64, i64)) {
    let status = Status::default();
    {
        let mut inner = status.lock();
        inner.position = Some(Position {
            last: "6".to_owned(),
            ..Position::before(Next::Offset(7))
        });
        inner.end = Some(End::Offset(end));
        inner.taken = 100;
    }
    status.is(poller);
    let stats = &status.stats(now)["consumer_stats"];
    assert_eq!(stats["pointer_based_lag"], expected.0);
    assert_eq!(stats["lag_in_millis"], expected.1);
}

#[test]
fn there_is_no_time_to_count_from_before_the_first_message() {
    let status = Status::default();
    let mut inner = status.lock();
    inner.position = Some(Position::before(Next::Offset(0)));
    inner.end = Some(End::Offset(2));
    drop(inner);
    let consumer = &status.stats(1000)["consumer_stats"];
    assert_eq!(consumer["lag_in_millis"], 0);
    assert_eq!(consumer["pointer_based_lag"], 2);
}

#[rstest]
#[case::behind(true, 400)]
#[case::caught_up(false, 0)]
fn a_stream_that_does_not_count_says_how_late_it_is(#[case] is_behind: bool, #[case] late: i64) {
    let status = Status::default();
    {
        let mut inner = status.lock();
        inner.position = Some(Position::before(Next::After("5".to_owned())));
        inner.end = Some(End::Unknown { is_behind });
        inner.taken = 100;
    }
    let consumer = &status.stats(500)["consumer_stats"];
    assert_eq!(consumer["pointer_based_lag"], 0);
    assert_eq!(consumer["lag_in_millis"], late);
}

const TOLD: Told = Told {
    is_paused: false,
    is_blocked: false,
    on_error: OnError::Drop,
};

#[test]
fn a_shard_without_a_reader_is_at_nothing() {
    assert_eq!(
        shard(2, None, TOLD, "n"),
        json!({
            "shard": 2,
            "poller_state": "NONE",
            "error_policy": "DROP",
            "poller_paused": false,
            "write_block_enabled": false,
            "batch_start_pointer": "",
            "is_primary": true,
            "node": "n",
        })
    );
}

#[test]
fn a_shard_shows_the_last_message_it_took() {
    let status = Status::default();
    status.lock().position = Some(Position {
        last: "5".to_owned(),
        ..Position::before(Next::Offset(7))
    });
    status.is(Poller::Processing);
    let told = Told {
        is_blocked: true,
        on_error: OnError::Block,
        ..TOLD
    };
    let shown = shard(0, Some(status.seen()), told, "n");
    assert_eq!(shown["poller_state"], "PROCESSING");
    assert_eq!(shown["batch_start_pointer"], "KafkaOffset{offset=5}");
    assert_eq!(shown["error_policy"], "BLOCK");
    assert_eq!(shown["write_block_enabled"], true);
}

#[rstest]
#[case::neither(false, false, false)]
#[case::told_to(true, false, true)]
#[case::by_itself(false, true, true)]
fn paused(#[case] is_paused: bool, #[case] is_stuck: bool, #[case] expected: bool) {
    let status = Status::default();
    status.lock().is_stuck = is_stuck;
    let shown = shard(0, Some(status.seen()), Told { is_paused, ..TOLD }, "n");
    assert_eq!(shown["poller_paused"], expected);
}
