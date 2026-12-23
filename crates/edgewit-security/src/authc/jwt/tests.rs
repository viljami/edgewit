use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::hmac;
use rstest::rstest;
use serde_json::json;

use super::*;

/// `changeme` four times with dashes between, in base64: obviously no secret.
const KEY: &str = "Y2hhbmdlbWUtY2hhbmdlbWUtY2hhbmdlbWUtY2hhbmdlbWU=";

fn domain(mut config: Value) -> Result<Jwt, String> {
    if config.get("signing_key").is_none() {
        config["signing_key"] = json!(KEY);
    }
    let Value::Object(config) = config else {
        panic!("an object");
    };
    Jwt::new(config)
}

#[rstest]
#[case::bearer(json!({}), Some(("authorization", "Bearer a.b.c")), None, Some("a.b.c"))]
#[case::any_case(json!({}), Some(("authorization", "bearer  a.b.c ")), None, Some("a.b.c"))]
#[case::alone(json!({}), Some(("authorization", "a.b.c")), None, Some("a.b.c"))]
#[case::basic(json!({}), Some(("authorization", "Basic YTpi")), Some("token=t"), None)]
#[case::own_header(json!({"jwt_header": "X-Token"}), Some(("x-token", "a.b.c")), None, Some("a.b.c"))]
#[case::parameter(json!({"jwt_url_parameter": "token"}), None, Some("q=1&token=t"), Some("t"))]
#[case::header_first(json!({"jwt_url_parameter": "token"}), Some(("authorization", "h")), Some("token=t"), Some("h"))]
#[case::parameter_not_asked_for(json!({}), None, Some("token=t"), None)]
#[case::another_parameter(json!({"jwt_url_parameter": "token"}), None, Some("tokens=t"), None)]
#[case::nothing(json!({}), None, None, None)]
fn a_request_carries_its_token(
    #[case] config: Value,
    #[case] header: Option<(&str, &'static str)>,
    #[case] query: Option<&'static str>,
    #[case] expected: Option<&str>,
) {
    let jwt = domain(config).expect("a domain");
    let read = |name: &str| {
        header
            .filter(|(own, _)| *own == name)
            .map(|(_, value)| value)
    };
    assert_eq!(jwt.token(read, query), expected);
}

#[rstest]
#[case::no_key(json!({"signing_key": []}), "signing_key is missing")]
#[case::bad_key(json!({"signing_key": [KEY, "x!"]}), "a signing_key is neither")]
#[case::unknown(json!({"singing_key": "x"}), "unknown field `singing_key`")]
fn settings_that_cannot_be_used_are_refused(#[case] config: Value, #[case] why: &str) {
    let refusal = domain(config).expect_err("refused");
    assert!(refusal.contains(why), "{refusal}");
}

#[test]
fn settings_have_opensearchs_defaults() {
    let claims = domain(json!({"required_audience": "one, two,"}))
        .expect("a domain")
        .claims;
    let expected = Claims {
        audience: vec!["one".to_owned(), "two".to_owned()],
        skew: 30,
        ..Claims::default()
    };
    assert_eq!(claims, expected);
}

#[test]
fn only_a_token_signed_with_a_key_of_the_domain_signs_in() {
    let part = |value: Value| URL_SAFE_NO_PAD.encode(value.to_string());
    let signed = format!(
        "{}.{}",
        part(json!({"alg": "HS256"})),
        part(json!({"sub": "ann"}))
    );
    let other = "b3RoZXItb3RoZXItb3RoZXItb3RoZXItb3RoZXItb3RoZXI=";
    let jwt = domain(json!({"signing_key": [other, KEY]})).expect("a domain");
    for (secret, expected) in [
        (
            &b"changeme-changeme-changeme-changeme"[..],
            Ok("ann".to_owned()),
        ),
        (
            &b"unknown-unknown-unknown-unknown-"[..],
            Err(Refusal::Signature),
        ),
    ] {
        let signature = hmac::sign(
            &hmac::Key::new(hmac::HMAC_SHA256, secret),
            signed.as_bytes(),
        );
        let token = format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature));
        assert_eq!(jwt.user(&token, 0).map(|user| user.name), expected);
    }
}
