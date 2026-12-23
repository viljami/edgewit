use super::*;

fn at(ms: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_millis(ms)
}

fn transfers() -> Stats {
    Stats {
        started: 5,
        succeeded: 3,
        failed: 2,
        started_bytes: 50,
        succeeded_bytes: 30,
        failed_bytes: 20,
        failed_in_a_row: 1,
        last_bytes: 7,
        took: Duration::from_millis(90),
        last_success: Some(at(1_000)),
        ..Stats::default()
    }
}

fn primary(stats: BackupStats) -> Value {
    show(&Primary {
        shard: ("uuid".to_owned(), 0),
        node: "n1".to_owned(),
        stats,
    })
}

#[test]
fn a_shard_that_uploaded_nothing_has_empty_sections() {
    assert_eq!(
        primary(BackupStats::default()),
        json!({
            "routing": {"state": "STARTED", "primary": true, "node": "n1"},
            "segment": {"download": {}, "upload": {}},
            "translog": {"upload": {}, "download": {}},
        })
    );
}

/// The fields of OpenSearch 3.10.1 for a restored shard.
#[test]
fn a_restored_shard_shows_every_section() {
    let shown = primary(BackupStats {
        commits: transfers(),
        records: transfers(),
        lag: Lag {
            committed: Some(at(900)),
            uploaded: Some(at(400)),
            commits: 2,
            bytes: 11,
        },
        brought: Some((transfers(), transfers())),
    });
    let zero = json!({"moving_avg": 0.0});
    let sizes = json!({"started_bytes": 50, "succeeded_bytes": 30, "failed_bytes": 20});
    let uploads = json!({"started": 5, "succeeded": 3, "failed": 2});
    assert_eq!(
        shown["segment"],
        json!({
            "download": {
                "last_sync_timestamp": 1_000,
                "total_download_size": sizes,
                "download_size_in_bytes": {"last_successful": 7, "moving_avg": 0.0},
                "download_speed_in_bytes_per_sec": zero,
            },
            "upload": {
                "local_refresh_timestamp_in_millis": 900,
                "remote_refresh_timestamp_in_millis": 400,
                "refresh_time_lag_in_millis": 500,
                "refresh_lag": 2,
                "bytes_lag": 11,
                "backpressure_rejection_count": 0,
                "consecutive_failure_count": 1,
                "total_uploads": uploads,
                "total_upload_size": sizes,
                "remote_refresh_size_in_bytes": {"last_successful": 7, "moving_avg": 0.0},
                "upload_speed_in_bytes_per_sec": zero,
                "remote_refresh_latency_in_millis": zero,
            },
        })
    );
    assert_eq!(
        shown["translog"],
        json!({
            "upload": {
                "last_successful_upload_timestamp": 1_000,
                "total_uploads": uploads,
                "total_upload_size": sizes,
                "total_upload_time_in_millis": 90,
                "upload_size_in_bytes": zero,
                "upload_speed_in_bytes_per_sec": zero,
                "upload_time_in_millis": zero,
            },
            "download": {
                "last_successful_download_timestamp": 1_000,
                "total_downloads": {"succeeded": 3},
                "total_download_size": {"succeeded_bytes": 30},
                "total_download_time_in_millis": 90,
                "download_size_in_bytes": zero,
                "download_speed_in_bytes_per_sec": zero,
                "download_time_in_millis": zero,
            },
        })
    );
}

#[test]
fn an_uploaded_shard_has_no_lag() {
    let stats = BackupStats {
        commits: transfers(),
        lag: Lag {
            committed: Some(at(900)),
            uploaded: Some(at(400)),
            ..Lag::default()
        },
        ..BackupStats::default()
    };
    let shown = primary(stats);
    assert_eq!(shown["segment"]["upload"]["refresh_time_lag_in_millis"], 0);
}
