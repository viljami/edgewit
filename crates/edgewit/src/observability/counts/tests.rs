use super::*;

/// What `counts` shows a minute after `at`.
fn after(counts: &Counts, at: i64) -> Value {
    counts.shown(at + INTERVAL)
}

#[test]
fn the_last_whole_minute_is_shown() {
    let counts = Counts::default();
    counts.answered(0);
    counts.answered(INTERVAL - 1);
    counts.answered(INTERVAL);
    counts.failed("opensearch_status", 5);
    counts.denied(6);

    let now = counts.shown(5);
    assert_eq!(
        (&now["request_total"], &now["success_count"]),
        (&json!(3), &json!(0))
    );
    let first = after(&counts, 0);
    assert_eq!(first["success_count"], json!(2));
    assert_eq!(first["request_count"], json!(2));
    assert_eq!(first["exception"]["opensearch_status"], json!(1));
    assert_eq!(first["exception"]["io"], json!(0));
    assert_eq!(first["permission_user_error"], json!(1));
    let second = after(&counts, INTERVAL);
    assert_eq!(second["success_count"], json!(1));
    assert_eq!(second["exception"]["opensearch_status"], json!(0));
}

#[test]
fn old_minutes_are_forgotten() {
    let counts = Counts::default();
    counts.answered(0);
    counts.answered(2 * INTERVAL);
    assert_eq!(after(&counts, 0)["success_count"], json!(0));
    counts.answered(3 * INTERVAL);
    assert_eq!(after(&counts, 2 * INTERVAL)["success_count"], json!(1));
    assert_eq!(after(&counts, 0)["request_total"], json!(3));
}
