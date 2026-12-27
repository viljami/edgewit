use rstest::rstest;
use serde_json::json;

use super::*;

#[rstest]
#[case::short(Duration::from_millis(20), "20ms")]
#[case::long(Duration::from_millis(1500), "1.5s")]
fn a_search_that_takes_too_long_says_so(#[case] limit: Duration, #[case] shown: &str) {
    let reason = format!("cancelled task with reason: Cancellation timeout of {shown} is expired");
    let cause = json!({"type": "task_cancelled_exception", "reason": reason});
    for (index, shard) in [("logs", 0), ("", -1)] {
        let body = OpenSearchError::from(expired(limit, index)).body();
        assert_eq!(body["status"], 500);
        let failed = &body["error"]["failed_shards"][0];
        assert_eq!(
            (&failed["shard"], &failed["reason"]),
            (&json!(shard), &cause)
        );
    }
}

#[rstest]
#[case::no_limit(None, true)]
#[case::enough(Some(Duration::from_secs(60)), true)]
#[case::too_little(Some(Duration::from_millis(1)), false)]
#[tokio::test]
async fn only_a_search_within_its_limit_answers(
    #[case] limit: Option<Duration>,
    #[case] answers: bool,
) {
    let search = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        Ok(json!({}))
    };
    assert_eq!(within(limit, "logs", search).await.is_ok(), answers);
}
