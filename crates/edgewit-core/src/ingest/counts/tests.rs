use std::time::Instant;

use super::*;

#[test]
fn an_operation_counts_its_runs_and_which_of_them_failed() {
    let operation = Arc::new(Operation::default());
    let since = Instant::now()
        .checked_sub(Duration::from_millis(1500))
        .expect("a machine that runs for longer");
    for failed in [false, true, false] {
        Ended::now(&operation, since, failed).count();
    }
    let shown = operation.shown();
    let millis = shown["time_in_millis"].as_u64().unwrap();
    assert!((4500..60_000).contains(&millis), "{millis}");
    let expected = json!({"count": 3, "time_in_millis": millis, "current": 0, "failed": 1});
    assert_eq!(shown, expected);
}
