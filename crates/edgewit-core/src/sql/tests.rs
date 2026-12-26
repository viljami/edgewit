use serde_json::json;

use super::{Failure, SqlError};

#[test]
fn an_engine_error_is_wrapped_as_the_sql_plugin_wraps_it() {
    let error = SqlError::engine(&Failure {
        status: 404,
        kind: "index_not_found_exception".to_owned(),
        reason: "no such index [nope]".to_owned(),
        index: Some("nope".to_owned()),
    });

    assert_eq!(
        error.render(),
        json!({"error": {
            "reason": "Error occurred in OpenSearch engine: no such index [nope]",
            "details": "[nope] IndexNotFoundException[no such index [nope]]\nFor more details, please send request for Json format to see the raw response from OpenSearch engine.",
            "type": "IndexNotFoundException",
        }, "status": 404})
    );
}

#[test]
fn a_parser_error_names_the_token_and_the_place_after_it() {
    assert_eq!(
        SqlError::parser("FROM", 11).render(),
        json!({"error": {"reason": "Invalid SQL query", "details": "ERROR. token : FROM, pos : 11",
                         "type": "ParserException"}, "status": 400})
    );
}

#[test]
fn a_failure_names_what_the_shards_failed_for() {
    let cause = json!({"type": "query_shard_exception", "reason": "no", "index": "logs"});
    let shards = json!({"error": {"type": "search_phase_execution_exception",
        "reason": "all shards failed", "root_cause": [cause]}, "status": 400});
    let whole = json!({"error": {"type": "index_closed_exception", "reason": "closed",
        "index": "logs", "root_cause": [{"type": "other", "reason": "other"}]}, "status": 400});
    let reduced = json!({"error": {"type": "search_phase_execution_exception", "reason": "", "root_cause": [],
        "caused_by": {"type": "circuit_breaking_exception", "reason": "too large"}}, "status": 429});
    let bare = json!({"error": {"type": "search_phase_execution_exception",
        "reason": "all shards failed", "root_cause": []}, "status": 503});
    let failure = |kind: &str, reason: &str, status, index: Option<&str>| Failure {
        status,
        kind: kind.to_owned(),
        reason: reason.to_owned(),
        index: index.map(str::to_owned),
    };

    assert_eq!(
        Failure::of(400, &shards),
        failure("query_shard_exception", "no", 400, Some("logs"))
    );
    assert_eq!(
        Failure::of(400, &whole),
        failure("index_closed_exception", "closed", 400, Some("logs"))
    );
    assert_eq!(
        Failure::of(429, &reduced),
        failure("circuit_breaking_exception", "too large", 429, None)
    );
    assert_eq!(
        Failure::of(503, &bare),
        failure(
            "search_phase_execution_exception",
            "all shards failed",
            503,
            None
        )
    );
}
