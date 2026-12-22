//! What a rule's body may hold.

use rstest::rstest;
use serde_json::{Value, json};

use super::{parse, run::reason, start_again, store};

#[test]
fn a_rule_has_defaults() {
    let rule = parse("up", br#"{"index": "logs-*", "target": "central"}"#).expect("a rule");
    assert_eq!(rule.target_of("logs-1"), "logs-1");
    assert_eq!(
        (rule.batch_size, rule.on_error),
        (1000, store::OnError::Stop)
    );
}

#[rstest]
#[case::name("Up", json!({"index": "a", "target": "t"}),
    "invalid rule name [Up]: use lowercase letters, digits, _ and -")]
#[case::list("up", json!({"index": "a,b", "target": "t"}),
    "[index] must be one index name or one wildcard pattern")]
#[case::one_target_for_many("up", json!({"index": "a-*", "target": "t", "target_index": "all"}),
    "[target_index] must contain {index} when [index] is a pattern, so that each index gets its own")]
#[case::batch_size("up", json!({"index": "a", "target": "t", "batch_size": 0}),
    "[batch_size] must be a number from 1 to 10000")]
#[case::a_url("up", json!({"index": "a", "target": "t", "url": "http://x"}),
    "Failed to parse the forwarding rule: unknown field `url`, expected one of `index`, `target`, `target_index`, \
     `batch_size`, `on_error` at line 1 column 31")]
fn a_bad_rule_is_refused(#[case] name: &str, #[case] body: Value, #[case] why: &str) {
    let error = parse(name, body.to_string().as_bytes()).expect_err("a refusal");
    let (kind, text) = reason(error);
    assert_eq!(
        (kind.as_str(), text.as_str()),
        ("illegal_argument_exception", why)
    );
}

#[test]
fn resuming_an_expired_index_starts_from_the_beginning() {
    let mut rule = parse("up", br#"{"index": "a-*", "target": "t"}"#).expect("a rule");
    for (index, kind) in [
        ("a-1", super::run::EXPIRED),
        ("a-2", "mapper_parsing_exception"),
    ] {
        let progress = store::Progress {
            cursor: Some("9".to_owned()),
            error: Some(store::Failure {
                state: store::State::Stopped,
                kind: kind.to_owned(),
                reason: String::new(),
                id: None,
            }),
            ..store::Progress::default()
        };
        rule.indices.insert(index.to_owned(), progress);
    }
    start_again(&mut rule);
    assert_eq!(rule.indices["a-1"].cursor, None);
    assert_eq!(rule.indices["a-2"].cursor.as_deref(), Some("9"));
    assert!(
        rule.indices
            .values()
            .all(|progress| progress.error.is_none())
    );
}
