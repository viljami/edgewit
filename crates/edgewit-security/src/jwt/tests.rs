//! What a token signs in as; the expected answers are those of OpenSearch 3.10.1 for the same tokens.

use rstest::rstest;
use serde_json::json;

use super::*;

const NOW: i64 = 1_800_000_000;

/// The unsigned token with `claims`.
fn text(claims: &Value) -> String {
    let part = |value: &Value| URL_SAFE_NO_PAD.encode(value.to_string());
    format!("{}.{}.", part(&json!({"alg": "HS256"})), part(claims))
}

fn user(claims: &Value, wanted: &Claims) -> Result<User, Refusal> {
    let text = text(claims);
    Token::read(&text).expect("a token").user(wanted, NOW)
}

fn path(names: &[&str]) -> Vec<String> {
    names.iter().map(|&name| name.to_owned()).collect()
}

fn thirty_seconds() -> Claims {
    Claims {
        skew: 30,
        ..Claims::default()
    }
}

#[rstest]
#[case::no_times(json!({}), None)]
#[case::valid(json!({"exp": NOW + 1, "nbf": NOW - 1}), None)]
#[case::expired_within_the_tolerance(json!({"exp": NOW - 29}), None)]
#[case::expired(json!({"exp": NOW - 30}), Some(Refusal::Expired))]
#[case::a_fraction(json!({"exp": 1_800_000_010.5}), None)]
#[case::no_number(json!({"exp": "later"}), Some(Refusal::Expired))]
#[case::early_within_the_tolerance(json!({"nbf": NOW + 30}), None)]
#[case::early(json!({"nbf": NOW + 31}), Some(Refusal::NotYetValid))]
#[case::early_and_no_number(json!({"nbf": true}), Some(Refusal::NotYetValid))]
#[case::issued_in_the_future(json!({"iat": NOW + 900}), None)]
fn times_hold_within_the_tolerance(#[case] times: Value, #[case] refusal: Option<Refusal>) {
    let mut claims = times;
    claims["sub"] = json!("ann");
    assert_eq!(user(&claims, &thirty_seconds()).err(), refusal);
}

#[rstest]
#[case::none(json!({}), &[], None, None)]
#[case::text(json!({"aud": "edge"}), &["other", "edge"], None, None)]
#[case::list(json!({"aud": ["a", "edge"]}), &["edge"], None, None)]
#[case::wrong(json!({"aud": "edges"}), &["edge"], None, Some(Refusal::Audience))]
#[case::missing(json!({}), &["edge"], None, Some(Refusal::Audience))]
#[case::issuer(json!({"iss": "https://idp"}), &[], Some("https://idp"), None)]
#[case::wrong_issuer(json!({"iss": "https://other"}), &[], Some("https://idp"), Some(Refusal::Issuer))]
#[case::no_issuer(json!({}), &[], Some("https://idp"), Some(Refusal::Issuer))]
fn a_token_is_for_this_audience_and_from_this_issuer(
    #[case] mut claims: Value,
    #[case] audience: &[&str],
    #[case] issuer: Option<&str>,
    #[case] refusal: Option<Refusal>,
) {
    claims["sub"] = json!("ann");
    let wanted = Claims {
        audience: path(audience),
        issuer: issuer.map(str::to_owned),
        ..Claims::default()
    };
    assert_eq!(user(&claims, &wanted).err(), refusal);
}

#[rstest]
#[case::subject(&[], json!({"sub": "ann"}), Some("ann"))]
#[case::spaces(&["id"], json!({"id": " ann "}), Some("ann"))]
#[case::nested(&["a", "b"], json!({"a": {"b": "nest"}}), Some("nest"))]
#[case::number(&["id"], json!({"id": 5}), Some("5"))]
#[case::number_as_subject(&[], json!({"sub": 5}), None)]
#[case::empty(&[], json!({"sub": ""}), None)]
#[case::missing(&["id"], json!({"sub": "ann"}), None)]
#[case::null(&["id"], json!({"id": null}), None)]
#[case::list(&["id"], json!({"id": ["ann"]}), None)]
fn the_name_is_a_claim(#[case] key: &[&str], #[case] claims: Value, #[case] name: Option<&str>) {
    let wanted = Claims {
        subject: path(key),
        ..Claims::default()
    };
    let named = user(&claims, &wanted).map(|user| user.name);
    assert_eq!(named, name.map(str::to_owned).ok_or(Refusal::NoSubject));
}

#[rstest]
#[case::none(&[], json!("admin"), &[])]
#[case::text(&["roles"], json!("admin, x ,y,"), &["admin", "x", "y"])]
#[case::list(&["roles"], json!(["admin", " x ", 3, "admin"]), &["admin", "x", "3"])]
#[case::number(&["roles"], json!(5), &["5"])]
#[case::nested(&["roles", "all"], json!({"all": ["a", "b"]}), &["a", "b"])]
#[case::missing(&["other"], json!("admin"), &[])]
fn backend_roles_are_a_claim(
    #[case] key: &[&str],
    #[case] roles: Value,
    #[case] expected: &[&str],
) {
    let wanted = Claims {
        roles: path(key),
        ..Claims::default()
    };
    let user = user(&json!({"sub": "ann", "roles": roles}), &wanted).expect("a user");
    assert_eq!(user.backend_roles, expected);
}

#[test]
fn claims_are_attributes() {
    let claims =
        json!({"sub": "ann", "a": {"b": "c"}, "n": 7, "yes": true, "list": ["x", 1], "no": null});
    let user = user(&claims, &Claims::default()).expect("a user");
    let named: Vec<_> = user.named_attributes().collect();
    let named: Vec<_> = named
        .iter()
        .map(|(name, value)| (name.as_str(), *value))
        .collect();
    assert_eq!(
        named,
        [
            ("attr.jwt.a.b", "c"),
            ("attr.jwt.list", r#"["x",1]"#),
            ("attr.jwt.n", "7"),
            ("attr.jwt.sub", "ann"),
            ("attr.jwt.yes", "true"),
        ]
    );
}

#[rstest]
#[case::words("abc")]
#[case::two_parts("e30.e30")]
#[case::four_parts("e30.e30.e30.e30")]
#[case::no_json("YWJj.e30.")]
#[case::no_algorithm("e30.e30.")]
#[case::no_base64("e30.e30.***")]
fn what_is_no_token_is_malformed(#[case] text: &str) {
    assert_eq!(Token::read(text).err(), Some(Refusal::Malformed));
}

#[test]
fn a_token_with_critical_extensions_is_not_read() {
    let header = URL_SAFE_NO_PAD.encode(json!({"alg": "HS256", "crit": ["exp"]}).to_string());
    let token = format!("{header}.e30.");
    assert_eq!(Token::read(&token).err(), Some(Refusal::Malformed));
}

/// What a refused token is logged with, and never the token.
#[test]
fn a_refusal_says_why() {
    let text = Refusal::Expired.to_string();
    assert_eq!(text, "it has expired");
}
