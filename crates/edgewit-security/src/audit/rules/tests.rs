use rstest::rstest;
use serde_json::json;

use super::Rules;
use crate::audit::{Category, config::from_value};

fn rules(audit: &serde_json::Value) -> Rules {
    Rules::new(from_value(json!({"audit": audit})).unwrap())
}

#[rstest]
#[case::recorded(json!({}), Category::FailedLogin, "alice", "/logs/_search", true)]
#[case::disabled_by_default(json!({}), Category::Authenticated, "alice", "/", false)]
#[case::ignored_user(json!({}), Category::FailedLogin, "kibanaserver", "/", false)]
#[case::ignored_user_pattern(json!({"ignore_users": ["svc-*"]}), Category::FailedLogin, "svc-fluent", "/", false)]
#[case::ignored_path(json!({"ignore_requests": ["/_cluster/health"]}), Category::FailedLogin, "alice", "/_cluster/health", false)]
#[case::rest_off(json!({"enable_rest": false}), Category::FailedLogin, "alice", "/", false)]
#[case::rest_list(json!({"disabled_categories": [], "disabled_rest_categories": ["FAILED_LOGIN"]}), Category::FailedLogin, "alice", "/", false)]
fn rest_events(
    #[case] audit: serde_json::Value,
    #[case] category: Category,
    #[case] user: &str,
    #[case] path: &str,
    #[case] recorded: bool,
) {
    assert_eq!(rules(&audit).rest(category, user, path), recorded);
}

#[rstest]
#[case::recorded(json!({}), "indices:data/read/search", Some("SearchRequest"), true)]
#[case::internal(json!({}), "internal:transport/handshake", None, false)]
#[case::ignored_action(json!({"ignore_requests": ["indices:data/read/*"]}), "indices:data/read/search", Some("SearchRequest"), false)]
#[case::ignored_type(json!({"ignore_requests": ["SearchRequest"]}), "indices:data/read/search", Some("SearchRequest"), false)]
#[case::transport_off(json!({"enable_transport": false}), "indices:data/read/search", None, false)]
fn transport_events(
    #[case] audit: serde_json::Value,
    #[case] action: &str,
    #[case] kind: Option<&str>,
    #[case] recorded: bool,
) {
    assert_eq!(
        rules(&audit).transport(Category::MissingPrivileges, "alice", action, kind),
        recorded
    );
}

#[test]
fn disabled_audit_records_nothing() {
    let rules = Rules::new(from_value(json!({"enabled": false})).unwrap());
    assert!(!rules.rest(Category::FailedLogin, "alice", "/"));
    assert!(!rules.transport(
        Category::MissingPrivileges,
        "alice",
        "indices:data/read/search",
        None
    ));
}

#[rstest]
#[case::authorization_hidden(json!({}), "Authorization", false)]
#[case::authorization_any_case(json!({}), "authorization", false)]
#[case::authorization_shown(json!({"exclude_sensitive_headers": false}), "authorization", true)]
#[case::cookie_shown(json!({}), "cookie", true)]
#[case::cookie_ignored(json!({"ignore_headers": ["/(?i)cookie/"]}), "Cookie", false)]
fn headers(#[case] audit: serde_json::Value, #[case] name: &str, #[case] kept: bool) {
    assert_eq!(rules(&audit).keeps_header(name), kept);
}

#[rstest]
#[case::both_on(json!({}), true)]
#[case::body_off(json!({"log_request_body": false}), true)]
#[case::indices_off(json!({"resolve_indices": false}), true)]
#[case::both_off(json!({"log_request_body": false, "resolve_indices": false}), false)]
fn indices_are_resolved_unless_both_are_off(
    #[case] audit: serde_json::Value,
    #[case] resolved: bool,
) {
    assert_eq!(rules(&audit).resolves_indices(), resolved);
}

#[rstest]
#[case::on(json!({"compliance": {"external_config": true}}), true)]
#[case::by_default(json!({}), false)]
#[case::compliance_off(json!({"compliance": {"enabled": false, "external_config": true}}), false)]
#[case::audit_logging_off(json!({"enabled": false, "compliance": {"external_config": true}}), false)]
fn the_configuration_of_the_node_is_recorded_when_asked(
    #[case] config: serde_json::Value,
    #[case] recorded: bool,
) {
    let rules = Rules::new(serde_json::from_value(config).unwrap());

    assert_eq!(rules.external_config(), recorded);
}

#[rstest]
#[case::as_it_comes(json!({}), false)]
#[case::on(json!({"resolve_bulk_requests": true}), true)]
fn items_of_a_bulk_have_events_when_asked(#[case] audit: serde_json::Value, #[case] on: bool) {
    assert_eq!(rules(&audit).resolves_bulk(), on);
}
