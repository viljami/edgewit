use std::path::Path;

use edgewit_testkit_saml::{ISSUER, Provider, answer};
use rstest::rstest;
use serde_json::{Value, json};

use super::{
    settings::tests::{settings, with},
    *,
};

/// 2026-01-31T12:00:00Z.
const NOON: i64 = 1_769_860_800;
const TIMES: (&str, &str) = ("2026-01-31T12:00:00Z", "2026-01-31T12:05:00Z");

struct Case {
    provider: Provider,
    idp: Idp,
    saml: Saml,
}

/// A domain with `value` at `at` in its settings.
fn case(at: &str, value: Value) -> Case {
    let provider = Provider::generate();
    let settings = settings(&provider.metadata());
    Case {
        idp: Idp::read(&provider.metadata(), ISSUER).expect("a provider"),
        saml: with(&settings, at, value, Path::new("")).expect("a domain"),
        provider,
    }
}

impl Case {
    /// The token for an answer that `change` changed.
    fn token(&self, change: impl Fn(String) -> String) -> Result<String, Refusal> {
        let text = self.provider.sign(&change(answer(Some("_id"), TIMES)));
        let answer = Answer {
            text: &text,
            request: Some("_id"),
            address: None,
        };
        self.saml.exchange(&self.idp, answer, NOON)
    }

    fn user(&self) -> User {
        let token = self.token(|text| text).expect("a token");
        self.saml.user(&token, NOON).expect("a user")
    }
}

#[rstest]
#[case::the_name("/x", json!(null), "ann", &[])]
#[case::roles("/roles_key", json!("roles"), "ann", &["ops", "dev"])]
#[case::no_roles("/roles_key", json!("groups"), "ann", &[])]
#[case::another_name("/subject_key", json!("mail"), "ann@example.org", &[])]
#[case::no_setting("/subject_key", json!(""), "ann", &[])]
#[case::other_claims("/jwt", json!({"subject_key": "user"}), "ann", &[])]
fn an_answer_becomes_a_token_that_signs_in(
    #[case] at: &str,
    #[case] value: Value,
    #[case] name: &str,
    #[case] roles: &[&str],
) {
    let user = case(at, value).user();
    assert_eq!(user.name, name);
    assert_eq!(user.backend_roles, roles);
}

#[test]
fn a_token_has_the_claims_of_the_plugin() {
    let user = case("/subject_key", json!("mail")).user();
    let attributes: Vec<_> = user.attributes.iter().collect();
    let expected = [
        ("attr.jwt.exp", "1769864400"),
        ("attr.jwt.nbf", "1769860800"),
        ("attr.jwt.saml_ni", "ann"),
        ("attr.jwt.saml_nif", "u"),
        ("attr.jwt.saml_si", "_session"),
        ("attr.jwt.sub", "ann@example.org"),
    ];
    let expected = expected.map(|(name, value)| (name.to_owned(), value.to_owned()));
    assert_eq!(
        attributes,
        expected.iter().map(|(a, b)| (a, b)).collect::<Vec<_>>()
    );
}

#[test]
fn roles_can_be_in_one_text() {
    let provider = Provider::generate();
    let mut all = settings(&provider.metadata());
    all["roles_key"] = json!("roles");
    let case = Case {
        idp: Idp::read(&provider.metadata(), ISSUER).expect("a provider"),
        saml: with(&all, "/roles_seperator", json!(";"), Path::new("")).expect("a domain"),
        provider,
    };
    let token = case.token(|text| text.replace(">ops<", ">ops;admin<"));
    let user = case.saml.user(&token.expect("a token"), NOON);
    assert_eq!(user.expect("a user").backend_roles, ["ops", "admin", "dev"]);
}

/// The token lives as long as its settings say, give or take the clocks.
#[rstest]
#[case::unset(json!(null), None, Some(60))]
#[case::with_the_session(json!(null), Some("12:20"), Some(20))]
#[case::always(json!("NOW+5"), Some("12:20"), Some(5))]
#[case::after_the_session(json!("SESSION+5"), Some("12:20"), Some(25))]
#[case::no_session(json!("SESSION"), None, None)]
fn a_token_expires(
    #[case] expiry: Value,
    #[case] ends: Option<&str>,
    #[case] minutes: Option<i64>,
) {
    let case = case("/jwt/expiry", expiry);
    let token = case.token(|text| match ends {
        Some(ends) => text.replace(
            "\"_session\"",
            &format!("\"_session\" SessionNotOnOrAfter=\"2026-01-31T{ends}:00Z\""),
        ),
        None => text,
    });
    let Some(minutes) = minutes else {
        assert!(matches!(token, Err(Refusal::Why(why)) if why.contains("SessionNotOnOrAfter")));
        return;
    };
    let token = token.expect("a token");
    let last = NOON + minutes * 60 + SKEW;
    assert!(case.saml.user(&token, last - 1).is_ok());
    assert_eq!(case.saml.user(&token, last), Err(jwt::Refusal::Expired));
}

#[test]
fn a_token_of_someone_else_does_not_count() {
    let token = case("/x", json!(null)).token(|text| text).expect("a token");
    let same_key = case("/x", json!(null));
    assert!(same_key.saml.user(&token, NOON).is_ok(), "as on every node");
    let other = case(
        "/exchange_key",
        json!("changeme-changeme-changeme-changeme-too"),
    );
    let refusal = other.saml.user(&token, NOON);
    assert_eq!(refusal, Err(jwt::Refusal::Signature));
}

#[test]
fn a_user_without_the_attribute_with_its_name_is_refused() {
    let token = case("/subject_key", json!("login")).token(|text| text);
    let why = "it has no attribute [login]".to_owned();
    assert_eq!(token, Err(Refusal::Why(why)));
}

/// Dashboards names the place that took the answer, when it is another than usual.
#[rstest]
#[case::usual("", None, true)]
#[case::path(
    "/idpinitiated",
    Some("/_opendistro/_security/saml/acs/idpinitiated"),
    true
)]
#[case::whole(
    "/x",
    Some("http://localhost:5601/_opendistro/_security/saml/acs/x"),
    true
)]
#[case::another("/x", Some("/y"), false)]
fn an_answer_is_for_one_address(
    #[case] more: &str,
    #[case] address: Option<&str>,
    #[case] expected: bool,
) {
    let case = case("/kibana_url", json!("http://localhost:5601/"));
    let text = answer(None, TIMES).replace("saml/acs\"", &format!("saml/acs{more}\""));
    let text = case.provider.sign(&text);
    let answer = Answer {
        text: &text,
        request: None,
        address,
    };
    let token = case.saml.exchange(&case.idp, answer, NOON);
    assert_eq!(token.is_ok(), expected, "{token:?}");
}

/// The message in the address `address`, which holds it in stored blocks.
fn message(address: &str) -> String {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let (_, query) = address.split_once("SAMLRequest=").expect("a request");
    let end = query.find(['&', '"']).unwrap_or(query.len());
    let text = query[..end]
        .replace("%2B", "+")
        .replace("%2F", "/")
        .replace("%3D", "=");
    let bytes = STANDARD.decode(text).expect("base64");
    String::from_utf8(bytes[5..].to_vec()).expect("text")
}

#[rstest]
#[case::plain("/x", json!(null), true, false)]
#[case::always("/sp/forceAuthn", json!(true), true, true)]
#[case::no_way_out("/x", json!(null), false, true)]
fn a_user_is_sent_to_the_provider(
    #[case] at: &str,
    #[case] value: Value,
    #[case] signs_out: bool,
    #[case] again: bool,
) {
    let Case { mut idp, saml, .. } = case(at, value);
    if !signs_out {
        idp.sign_out = None;
    }
    let header = saml.challenge(&idp, "_id", NOON);
    let start = r#"X-Security-IdP realm="OpenSearch Security" location="http://idp.example/sso?SAMLRequest="#;
    assert!(header.starts_with(start), "{header}");
    assert!(header.ends_with(r#"" requestId="_id""#), "{header}");
    let message = message(&header);
    for part in [
        r#"ID="_id""#,
        r#"IssueInstant="2026-01-31T12:00:00Z""#,
        r#"AssertionConsumerServiceURL="http://localhost:5601/_opendistro/_security/saml/acs""#,
        "<saml:Issuer>edgewit-sp</saml:Issuer>",
    ] {
        assert!(message.contains(part), "{message}");
    }
    assert_eq!(message.contains("ForceAuthn"), again, "{message}");
}

#[test]
fn a_user_signs_out_at_the_provider() {
    let by_mail = case("/subject_key", json!("mail"));
    let Case { mut idp, saml, .. } = case("/x", json!(null));
    for user in [by_mail.user(), case("/x", json!(null)).user()] {
        assert!(saml.knows(&user));
        let address = saml.sign_out(&idp, &user.attributes, "_id", NOON);
        let address = address.expect("an address");
        assert!(address.starts_with("http://idp.example/slo?SAMLRequest="));
        let message = message(&address);
        let expected =
            "<saml:NameID>ann</saml:NameID><samlp:SessionIndex>_session</samlp:SessionIndex>";
        assert!(message.contains(expected), "{message}");
    }
    let user = by_mail.user();
    idp.sign_out = None;
    assert_eq!(saml.sign_out(&idp, &user.attributes, "_id", NOON), None);
    let mut internal = user;
    internal.attributes.clear();
    assert!(!saml.knows(&internal));
}

#[rstest]
#[case("urn:oasis:names:tc:SAML:1.1:nameid-format:unspecified", "u")]
#[case("urn:oasis:names:tc:SAML:1.1:nameid-format:emailAddress", "email")]
#[case("urn:oasis:names:tc:SAML:1.1:nameid-format:X509SubjectName", "sn")]
#[case("urn:oasis:names:tc:SAML:2.0:nameid-format:kerberos", "ker")]
#[case("urn:oasis:names:tc:SAML:2.0:nameid-format:entity", "ent")]
#[case("urn:oasis:names:tc:SAML:2.0:nameid-format:persistent", "p")]
#[case("urn:oasis:names:tc:SAML:2.0:nameid-format:transient", "t")]
#[case("urn:other", "urn:other")]
fn kinds_of_names_are_short(#[case] format: &str, #[case] expected: &str) {
    assert_eq!(short(format), expected);
}

#[test]
fn each_request_has_an_id_of_its_own() {
    let ids = [new_id(), new_id()];
    assert_ne!(ids[0], ids[1]);
    assert!(ids.iter().all(|id| id.starts_with('_') && id.len() == 33));
}
