use rstest::rstest;
use serde_json::{Value, json};

use super::{ID, channel, webhook_url};

#[rstest]
#[case::whole(json!({"url": "http://a.example/x?y=1", "host": "b"}), "http://a.example/x?y=1")]
#[case::host(json!({"url": null, "host": "a.example", "port": -1}), "https://a.example")]
#[case::parts(
    json!({"scheme": "http", "host": "a.example", "port": 8080, "path": "/in/box", "query_params": {"a b": "c&d", "e": "f"}}),
    "http://a.example:8080/in/box?a%20b=c%26d&e=f"
)]
fn a_webhook_has_a_url_or_its_parts(#[case] fields: Value, #[case] expected: &str) {
    assert_eq!(webhook_url(fields.as_object().unwrap()), expected);
}

#[rstest]
#[case::slack("slack", json!({"url": "https://hooks.slack.com/services/x"}), "slack")]
#[case::webhook(
    "custom_webhook",
    json!({"url": "https://a.example/", "header_params": {"x": "y"}}),
    "webhook"
)]
fn an_address_is_a_channel(#[case] kind: &str, #[case] fields: Value, #[case] expected: &str) {
    let channels = channel(kind, fields.as_object().unwrap()).unwrap();
    let config = &channels.get(ID).unwrap().config;
    assert_eq!(config.body.kind(), expected);
    assert!(config.enabled);
}

#[test]
fn an_address_that_is_no_url_is_refused() {
    let fields = json!({"url": "not a url"});
    assert!(channel("custom_webhook", fields.as_object().unwrap()).is_err());
}
