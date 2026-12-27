//! How a change keeps secrets that it does not show.

use rstest::rstest;
use serde_json::{Map, Value, json};

use super::{Given, HeldBack};

fn section(value: &Value) -> Map<String, Value> {
    value.as_object().expect("an object").clone()
}

fn given() -> Given {
    Given(section(&json!({"authc": {"id": {
        "secret": "changeme",
        "keys": [{"name": "a"}, {"secret": "changeme-b"}],
    }}})))
}

#[test]
fn a_hidden_secret_stays_where_it_is() {
    let mut next = section(&json!({"authc": {"id": {
        "secret": "**********",
        "keys": [{"name": "**"}, {"secret": "**********"}],
        "more": "text",
    }}}));
    given().complete(&mut next).expect("secrets");
    let expected = json!({"authc": {"id": {
        "secret": "changeme",
        "keys": [{"name": "**"}, {"secret": "changeme-b"}],
        "more": "text",
    }}});
    assert_eq!(next, section(&expected));
}

#[rstest]
#[case(json!({"authc": {"other": {"secret": "**********"}}}), "authc.other.secret")]
#[case(json!({"authc": {"id": {"keys": [{"secret": "**********"}]}}}), "authc.id.keys.0.secret")]
#[case(json!({"authz": "**********"}), "authz")]
fn a_hidden_secret_that_is_not_there_is_refused(#[case] next: Value, #[case] path: &str) {
    let refused = given().complete(&mut section(&next));
    assert_eq!(refused, Err(HeldBack(path.to_owned())));
}

#[test]
fn secrets_are_not_logged() {
    assert_eq!(format!("{:?}", given()), "Given(…)");
}
