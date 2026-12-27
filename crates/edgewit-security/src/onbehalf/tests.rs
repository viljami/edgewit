use std::sync::Arc;

use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use rstest::rstest;
use serde_json::{Value, json};

use super::{Issued, Keys};
use crate::{
    Security, Subject,
    fixtures::{HASH, PASSWORD, config},
    jwt::Key,
    password::Policy,
};

const NOW: i64 = 1_789_051_986;
const CLUSTER: &str = "ship";

/// `config.dynamic.on_behalf_of` with a signing key of `length` times eight bytes.
fn section(length: usize) -> Value {
    json!({
        "enabled": true,
        "signing_key": STANDARD.encode("changeme".repeat(length)),
        "encryption_key": STANDARD.encode("changeme".repeat(4)),
    })
}

fn without(name: &str) -> Value {
    let mut section = section(8);
    section.as_object_mut().expect("section").remove(name);
    section
}

fn keys(section: Value) -> Keys {
    Keys::new(section).expect("keys")
}

fn security() -> Security {
    let users = format!("kirk:\n  hash: \"{HASH}\"\n  backend_roles: [captain]\n");
    let mapping = "readall:\n  backend_roles: [captain]\nown_index:\n  users: [kirk]\n";
    Security::new(config(&users, "", mapping, ""), Policy::default())
}

fn kirk() -> Arc<Subject> {
    let kirk = security().authenticate("kirk", PASSWORD, None);
    kirk.expect("authenticated")
}

fn issue(keys: &Keys, body: &Value) -> Result<Issued, String> {
    keys.issue(body, &kirk(), CLUSTER, NOW)
}

/// A token with the claims of one of ours and `change`d, signed with the same key.
fn signed(change: Value) -> String {
    let mut claims = json!({
        "sub": "kirk", "aud": "s", "iss": CLUSTER, "exp": NOW + 1, "nbf": NOW, "roles": "readall",
    });
    let claims = claims.as_object_mut().expect("claims");
    let Value::Object(change) = change else {
        panic!("the change is no object");
    };
    claims.extend(change);
    claims.retain(|_, value| !value.is_null());
    let key = Key::hs512("changeme".repeat(8).into_bytes()).expect("key");
    key.token(claims).expect("token")
}

#[rstest]
#[case::hidden("encryption_key_stays")]
#[case::plain("encryption_key")]
fn a_token_signs_its_user_in_with_the_roles_of_then(#[case] left_out: &str) {
    let keys = keys(without(left_out));
    let issued = issue(&keys, &json!({"service": "reports"})).expect("issued");

    let user = keys.user(&issued.token, CLUSTER, NOW).expect("user");
    assert_eq!(user.name, "kirk");
    assert_eq!(user.security_roles, ["own_index", "readall"]);
    assert!(user.backend_roles.is_empty());
    assert_eq!(user.attributes["attr.jwt.aud"], "reports");
    let roles = user.attributes.get("attr.jwt.roles").map(String::as_str);
    let expected = (left_out == "encryption_key").then_some("own_index,readall");
    assert_eq!(roles, expected);
}

#[test]
fn a_token_looks_as_opensearch_writes_it() {
    let keys = keys(without("encryption_key"));
    let issued = issue(&keys, &json!({})).expect("issued");
    let parts: Vec<Value> = issued
        .token
        .split('.')
        .take(2)
        .map(|part| {
            let bytes = URL_SAFE_NO_PAD.decode(part);
            serde_json::from_slice(&bytes.expect("base64")).expect("json")
        })
        .collect();

    assert_eq!(
        parts,
        [
            json!({"alg": "HS512"}),
            json!({
                "sub": "kirk", "aud": "self-issued", "iss": "ship", "iat": NOW, "nbf": NOW, "exp": NOW + 300,
                "roles": "own_index,readall",
            })
        ]
    );
}

#[test]
fn roles_that_opensearch_hid_are_read() {
    let hidden = "ueEp3MKjjARcnuYhiQkPQFcjaCMH5txeLc57Qv+ZiM2qntPizBB7AT4FzAM=";
    let token = signed(json!({"roles": null, "encrypted_roles": hidden}));

    let user = keys(section(8)).user(&token, CLUSTER, NOW).expect("user");
    assert_eq!(user.security_roles, ["certs", "all_access"]);
}

#[test]
fn the_same_roles_are_hidden_differently_each_time() {
    let keys = keys(section(8));
    let token = || issue(&keys, &json!({})).expect("issued").token;

    assert_ne!(token(), token());
}

#[rstest]
#[case::by_default(json!({}), 300)]
#[case::null(json!({"durationSeconds": null}), 300)]
#[case::a_number(json!({"durationSeconds": 1}), 1)]
#[case::a_text(json!({"durationSeconds": "599", "description": "nightly"}), 599)]
#[case::too_many(json!({"durationSeconds": 601}), 600)]
fn a_token_lives_ten_minutes_at_most(#[case] body: Value, #[case] seconds: i64) {
    let keys = keys(section(8));
    let issued = issue(&keys, &body).expect("issued");

    assert_eq!(issued.seconds, seconds);
    let at = |now| keys.user(&issued.token, CLUSTER, now).is_some();
    let lives = [NOW - 1, NOW, NOW + seconds - 1, NOW + seconds].map(at);
    assert_eq!(lives, [false, true, true, false]);
}

#[rstest]
#[case::no_object(json!([1]), "The body must be an object")]
#[case::unknown(json!({"x": 1}), "Unrecognized parameter: x")]
#[case::another_case(json!({"DurationSeconds": 1}), "Unrecognized parameter: DurationSeconds")]
#[case::a_word(json!({"durationSeconds": "x"}), "durationSeconds must be a number.")]
#[case::a_fraction(json!({"durationSeconds": 1.5}), "durationSeconds must be a number.")]
#[case::zero(json!({"durationSeconds": 0}), "The expiration time should be a positive integer")]
#[case::nobody(json!({"service": ""}), "Claims must be supplied with an audience value")]
#[case::null(json!({"service": null}), "Claims must be supplied with an audience value")]
#[case::a_service(json!({"service": 1}), "service must be a text")]
#[case::a_description(json!({"description": 1}), "description must be a text")]
fn a_request_is_refused(#[case] body: Value, #[case] why: &str) {
    assert_eq!(issue(&keys(section(8)), &body), Err(why.to_owned()));
}

#[rstest]
#[case::as_it_is(json!({}), true)]
#[case::of_another_cluster(json!({"iss": "other"}), false)]
#[case::without_an_issuer(json!({"iss": null}), false)]
#[case::without_an_audience(json!({"aud": null}), false)]
#[case::without_an_end(json!({"exp": null}), false)]
#[case::without_roles(json!({"roles": null}), false)]
#[case::without_a_name(json!({"sub": null}), false)]
#[case::roles_that_nobody_hid(json!({"encrypted_roles": "AAAA"}), false)]
fn a_signed_token_is_checked(#[case] change: Value, #[case] is_taken: bool) {
    let user = keys(section(8)).user(&signed(change), CLUSTER, NOW);

    assert_eq!(user.is_some(), is_taken);
}

#[test]
fn a_token_without_roles_gives_none() {
    let user = keys(section(8)).user(&signed(json!({"roles": ""})), CLUSTER, NOW);

    assert!(user.expect("user").security_roles.is_empty());
}

#[test]
fn a_token_that_others_signed_is_refused() {
    let own = issue(&keys(section(8)), &json!({})).expect("issued").token;

    assert!(keys(section(9)).user(&own, CLUSTER, NOW).is_none());
    assert!(keys(section(8)).user("x.y.z", CLUSTER, NOW).is_none());
    // Another algorithm with the same secret.
    let (_, rest) = own.split_once('.').expect("a header");
    let header = URL_SAFE_NO_PAD.encode(r#"{"alg":"none"}"#);
    let other = format!("{header}.{rest}");
    assert!(keys(section(8)).user(&other, CLUSTER, NOW).is_none());
}

#[rstest]
#[case::no_signing_key(without("signing_key"), "signing_key is missing")]
#[case::a_short_one(section(7), "signing_key is too short: it needs 512 bits")]
#[case::no_base64(json!({"enabled": true, "signing_key": "%"}), "signing_key is not in Base64")]
#[case::unknown(json!({"enabled": true, "x": 1}), "unknown field `x`, expected one of `enabled`, `signing_key`, `encryption_key`")]
fn keys_are_refused(#[case] section: Value, #[case] why: &str) {
    assert_eq!(Keys::new(section).expect_err("refused"), why);
}

#[test]
fn an_encryption_key_is_in_base64() {
    let mut section = section(8);
    section["encryption_key"] = "%".into();

    let why = Keys::new(section).expect_err("refused");
    assert_eq!(why, "encryption_key is not in Base64");
}

#[test]
fn keys_are_not_shown() {
    let shown = format!("{:?}", keys(section(8)));

    assert!(!shown.contains("change"), "{shown}");
    assert!(!shown.contains("99, 104"), "{shown}");
}
