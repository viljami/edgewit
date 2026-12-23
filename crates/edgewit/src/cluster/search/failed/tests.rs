use rstest::rstest;

use super::*;

#[rstest]
#[case::the_node_was_not_reached(503, "connection refused", true)]
#[case::the_node_is_not_ready(503, "", true)]
#[case::the_node_does_not_hold_the_shard(
    503,
    r#"{"error":{"type":"unavailable_shards_exception"},"status":503}"#,
    true
)]
#[case::the_search_itself_failed(
    503,
    r#"{"error":{"type":"search_phase_execution_exception"},"status":503}"#,
    false
)]
#[case::the_search_is_wrong(400, r#"{"error":{"type":"parsing_exception"},"status":400}"#, false)]
#[case::the_node_broke(500, "a shard search panicked", false)]
fn another_copy_is_asked_only_when_the_node_is_not_the_one(
    #[case] status: u16,
    #[case] body: &str,
    #[case] elsewhere: bool,
) {
    assert_eq!(
        super::elsewhere(&failed(status, body.to_owned())).is_some(),
        elsewhere
    );
}

const REFUSED: &str = r#"{"error":{"type":"search_phase_execution_exception","caused_by":
    {"type":"rejected_execution_exception","reason":"too many"}},"status":429}"#;

const TOO_LARGE: &str = r#"{"error":{"type":"search_phase_execution_exception","caused_by":
    {"type":"circuit_breaking_exception","reason":"too large"}},"status":429}"#;

#[rstest]
#[case::the_node_has_too_many_searches(REFUSED, Some(Elsewhere::Busy("too many".to_owned())))]
#[case::the_search_needs_too_much_memory(TOO_LARGE, None)]
fn only_a_busy_nodes_429_is_worth_asking_another_copy(
    #[case] body: &str,
    #[case] expected: Option<Elsewhere>,
) {
    assert_eq!(elsewhere(&failed(429, body.to_owned())), expected.as_ref());
}

/// Shard `number` of `logs`, refused with `reason`, or without a copy.
fn shard(number: u32, reason: Option<&str>) -> FailedShard {
    FailedShard {
        index: "logs".to_owned(),
        number,
        refusal: reason.map(|reason| Refusal {
            node: "a".to_owned(),
            reason: reason.to_owned(),
        }),
    }
}

async fn body(response: Response) -> Value {
    let body = axum::body::to_bytes(response.into_body(), usize::MAX).await;
    serde_json::from_slice(&body.expect("a body")).expect("JSON")
}

#[tokio::test]
async fn a_search_every_shard_of_which_was_refused_is_a_429_that_names_each_reason_once() {
    let shards = [0, 1].map(|number| shard(number, Some("too many")));
    let response = all_shards_failed("query", &shards);
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    let cause = json!({"type": "rejected_execution_exception", "reason": "too many"});
    assert_eq!(
        body(response).await,
        json!({
            "error": {
                "root_cause": [cause],
                "type": "search_phase_execution_exception",
                "reason": "all shards failed",
                "phase": "query",
                "grouped": true,
                "failed_shards": [{"shard": 0, "index": "logs", "node": "a", "reason": cause}],
                "caused_by": cause,
            },
            "status": 429,
        })
    );
}

#[rstest]
#[case::no_copy_at_all(&[shard(0, None)])]
#[case::one_refused_and_one_without_a_copy(&[shard(0, Some("too many")), shard(1, None)])]
fn a_search_with_a_shard_without_a_copy_is_a_503(#[case] shards: &[FailedShard]) {
    let response = all_shards_failed("query", shards);
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[rstest]
#[case::whole(&[], true)]
#[case::a_shard_without_a_copy(&[shard(0, None)], true)]
#[case::a_refused_shard(&[shard(0, Some("too many"))], false)]
fn a_search_inside_another_may_not_miss_a_refused_shard(
    #[case] shards: &[FailedShard],
    #[case] answered: bool,
) {
    let found = json!({"_shards": shards_with_failures(shards, 1)});
    let answer = whole(found);
    assert_eq!(answer.is_ok(), answered);
    if let Err(response) = answer {
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    }
}

#[rstest]
#[case::refused_by_every_node(&[shard(0, Some("too many"))], true, 429, "all shards failed")]
#[case::refused_by_one_node(&[shard(0, Some("too many"))], false, 429, "Partial shards failure")]
#[case::without_a_copy(
    &[shard(0, Some("too many")), shard(1, None)],
    false,
    503,
    "Search rejected due to missing shards [[logs][1]]. Consider using `allow_partial_search_results` setting to \
     bypass this error."
)]
#[tokio::test]
async fn a_search_that_wants_every_shard_says_why_it_cannot_have_them(
    #[case] shards: &[FailedShard],
    #[case] all: bool,
    #[case] status: u16,
    #[case] reason: &str,
) {
    let response = not_whole(shards, all);
    assert_eq!(response.status().as_u16(), status);
    let error = body(response).await["error"].take();
    let given = match status {
        503 => &error["caused_by"]["reason"],
        _ => &error["reason"],
    };
    assert_eq!(given, reason);
}
