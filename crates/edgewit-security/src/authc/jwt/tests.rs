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
    Jwt::new(false, config, Path::new("/config"))
}

fn openid(config: &Value) -> Result<Jwt, String> {
    let config = config.as_object().cloned().expect("an object");
    Jwt::new(true, config, Path::new("/config"))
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
#[case::no_key(json!({"signing_key": []}), "signing_key or jwks_uri is missing")]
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
fn only_a_token_signed_with_a_key_of_the_domain_or_its_provider_signs_in() {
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
        let token = Token::read(&token).expect("a token");
        assert_eq!(
            jwt.user(&token, &[], 0).map(|user| user.name),
            expected.clone()
        );
        let provided = openid(&json!({"openid_connect_url": "https://id"})).expect("a domain");
        let fetched = [Key::from_setting(KEY).expect("a key")];
        assert_eq!(
            provided.user(&token, &fetched, 0).map(|user| user.name),
            expected
        );
    }
}

#[test]
fn the_keys_come_from_the_provider() {
    let jwt = openid(&json!({
        "openid_connect_url": "https://id/discovery",
        "openid_connect_idp": {"enable_ssl": true, "pemtrustedcas_filepath": "ca.pem"},
        "idp_request_timeout_ms": 100,
        "refresh_rate_limit_count": 10,
        "cache_jwks_endpoint": true,
    }))
    .expect("a domain");
    let source = jwt.source().expect("a provider");
    assert_eq!(
        source.discovery.as_ref().expect("an address").path,
        "/discovery"
    );
    assert_eq!(source.key_set, None);
    assert_eq!(source.timeout, std::time::Duration::from_millis(100));
    let authorities = source.tls.pemtrustedcas_filepath.as_deref();
    assert_eq!(authorities, Some(Path::new("/config/ca.pem")));

    assert!(domain(json!({})).expect("a domain").source().is_none());
}

#[rstest]
#[case::no_provider(true, json!({}), "openid_connect_url is missing")]
#[case::another_type(false, json!({"openid_connect_url": "https://id"}), "openid_connect_url needs the type openid")]
#[case::both(false, json!({"jwks_uri": "https://id", "signing_key": KEY}), "signing_key has no effect")]
#[case::no_address(true, json!({"jwks_uri": "id"}), "jwks_uri: [id] is not an http:// or https:// address")]
#[case::unknown(true, json!({"openid_connect_url": "https://id", "openid_connect_idp": {"trust_all": true}}), "unknown field `trust_all`")]
fn a_provider_that_cannot_be_used_is_refused(
    #[case] is_openid: bool,
    #[case] config: Value,
    #[case] why: &str,
) {
    let config = config.as_object().cloned().expect("an object");
    let refusal = Jwt::new(is_openid, config, Path::new("")).expect_err("refused");
    assert!(refusal.contains(why), "{refusal}");
}
