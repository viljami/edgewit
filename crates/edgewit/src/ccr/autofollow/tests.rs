use axum::http::Method;
use rstest::rstest;

use super::parse;

fn reason(body: &str, method: &Method) -> String {
    let error = parse(body.as_bytes(), method).expect_err("refused");
    error.body()["error"]["reason"]
        .as_str()
        .expect("a reason")
        .to_owned()
}

#[test]
fn a_rule_is_read_from_its_body() {
    let body = r#"{"leader_alias":"edge-1","name":"logs","pattern":"logs-*",
        "follower_index_pattern":"copy-{{leader_index}}"}"#;
    let rule = parse(body.as_bytes(), &Method::POST).expect("a rule");
    assert_eq!(
        (
            rule.leader_alias.as_str(),
            rule.name.as_str(),
            rule.pattern.as_str()
        ),
        ("edge-1", "logs", "logs-*")
    );
    assert_eq!(rule.follower("a"), "copy-a");
}

#[rstest]
#[case::no_name(
    r#"{"leader_alias":"edge-1","pattern":"a*"}"#,
    Method::POST,
    "Validation Failed: 1: Missing connection or name in the request;"
)]
#[case::no_pattern(
    r#"{"leader_alias":"edge-1","name":"logs"}"#,
    Method::POST,
    "Validation Failed: 1: Missing pattern;"
)]
#[case::bad_name(
    r#"{"leader_alias":"edge-1","name":"_Logs","pattern":"a*"}"#,
    Method::POST,
    "Validation Failed: 1: Value _Logs must be lowercase;2: Value _Logs must not start with '_' or '-' or '+';"
)]
#[case::bad_pattern(
    r#"{"leader_alias":"edge-1","name":"logs","pattern":"-a?"}"#,
    Method::POST,
    "Validation Failed: 1: Autofollow pattern: -a? must not contain the following characters \
     [ , \", *, \\, <, |, ,, >, /, ?];2: Autofollow pattern: -a? must not start with '_' or '-';"
)]
#[case::follower_without_leader(
    r#"{"leader_alias":"edge-1","name":"logs","pattern":"a*","follower_index_pattern":"copy"}"#,
    Method::POST,
    "Validation Failed: 1: follower_index_pattern must contain the {{leader_index}} placeholder;"
)]
#[case::half_the_roles(
    r#"{"leader_alias":"edge-1","name":"logs","pattern":"a*","use_roles":{"leader_cluster_role":"r"}}"#,
    Method::POST, "Validation Failed: 1: Need roles for leader_cluster_role and follower_cluster_role;")]
#[case::remove_with_pattern(
    r#"{"leader_alias":"edge-1","name":"logs","pattern":"a*"}"#,
    Method::DELETE,
    "Validation Failed: 1: Unexpected pattern;"
)]
fn the_plugins_validation_failures(
    #[case] body: &str,
    #[case] method: Method,
    #[case] expected: &str,
) {
    assert_eq!(reason(body, &method), expected);
}
