//! The files are answers signed by another implementation, Python's signxml, with keys made for them alone. Their times are
//! around noon.

use edgewit_testkit_saml::{ADDRESS, ISSUER, Provider, SERVICE, SIGNATURE, answer};
use rstest::rstest;

use super::*;

/// 2026-01-31T12:00:00Z.
const NOON: i64 = 1_769_860_800;
const MINUTE: i64 = 60;
const RSA: &str = "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEA968QHhgj9Yvu63Jumf4fFKcHPnX3Riu37f+bTnNk15db4wDInutfNshbjAtQMJzzHmyY0W27Jn5OsF3vUQDVgp9WEKT9l58osojwFOnLOpGSUcuGNnOfLVxUNB3Lfa3Vt3ubhYf47eZ3dX+U/Fra6LBAiglLpRu9znaXLhglOERKxFpyNJkymIIoR1lPIs+33eEuB9gKDWOBYdXtI52tYhj2SPTjJkT11n5gXD0gx1YBIVvBlYEkZYjhANr7yaozVoYXrnC6UcfKIUIePToZDIU7czCRpHSfZrJW+fiwRGlfDe5OE6Q1yCJWqcF0TM/EhWAisrMXU6nMVhIQNJs/jwIDAQAB";
const CURVE: &str = "MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAEvOG4ICEsEg8vJjyoUFH/5CDIXzd3KIrTok/MjO6VcvPYBK7XmJMrcWKKumVHI3sQCWRiu3Gnc7qdv5YIRTtIWw==";
const ASSERTION_SIGNED: &str = include_str!("tests/assertion.xml");
const RESPONSE_SIGNED: &str = include_str!("tests/response.xml");

fn wanted() -> Wanted<'static> {
    Wanted {
        issuer: ISSUER,
        audience: SERVICE,
        address: ADDRESS,
        request: Some("_request"),
        now: NOON,
    }
}

fn keys() -> [Key; 2] {
    [CURVE, RSA].map(|key| Key::from_setting(key).expect("a key"))
}

fn why(refusal: Refusal) -> String {
    match refusal {
        Refusal::Key => "no key".to_owned(),
        Refusal::Why(why) => why,
    }
}

/// Reads an answer of a provider of this test, made at noon for five minutes, after `change` changed it.
fn signed(wanted: &Wanted<'_>, change: impl Fn(&str) -> String) -> Result<Identity, String> {
    let provider = Provider::generate();
    let times = ("2026-01-31T12:00:00Z", "2026-01-31T12:05:00Z");
    let text = provider.sign(&change(&answer(wanted.request, times)));
    let idp = super::super::Idp::read(&provider.metadata(), ISSUER).expect("a provider");
    Identity::read(&text, &idp.keys, wanted).map_err(why)
}

#[rstest]
#[case::the_assertion(ASSERTION_SIGNED)]
#[case::the_response(RESPONSE_SIGNED)]
#[case::both_with_sha512(include_str!("tests/both.xml"))]
#[case::inclusive_with_sha384(include_str!("tests/inclusive.xml"))]
#[case::an_elliptic_curve(include_str!("tests/curve.xml"))]
fn a_signed_answer_names_the_user(#[case] text: &str) {
    let user = Identity::read(text, &keys(), &wanted()).expect("a user");
    let values = |values: &[&str]| values.iter().map(|value| (*value).to_owned()).collect();
    let expected = Identity {
        name: "ann".to_owned(),
        format: Some("urn:oasis:names:tc:SAML:1.1:nameid-format:unspecified".to_owned()),
        session: Some("_s1".to_owned()),
        ends: Some(NOON + 60 * MINUTE),
        attributes: vec![
            ("roles".to_owned(), values(&["ops", "dev"])),
            ("mail".to_owned(), values(&["ann@example.org"])),
        ],
    };
    assert_eq!(user, expected);
    assert_eq!(user.values("mail"), ["ann@example.org"]);
    assert!(user.values("Mail").is_empty());
}

/// Comments, CDATA and entities do not change what is read, or what is signed.
#[test]
fn an_answer_that_is_written_oddly_is_read_as_it_is_signed() {
    let wanted = Wanted {
        request: None,
        ..wanted()
    };
    let text = include_str!("tests/odd.xml");
    let user = Identity::read(text, &keys(), &wanted).expect("a user");
    assert_eq!(user.name, "ann.b");
    assert_eq!(user.values("roles"), ["a & b <c> d", "<cdata>"]);
    assert_eq!((user.session.as_deref(), user.ends), (Some("_s1"), None));
}

#[rstest]
#[case::not_signed(include_str!("tests/unsigned.xml"), "it is not signed")]
#[case::another_document("<Response/>", "no SAML 2.0 Response")]
#[case::no_xml("", "not readable XML")]
fn an_answer_that_nobody_signed_is_refused(#[case] text: &str, #[case] expected: &str) {
    let refusal = Identity::read(text, &keys(), &wanted()).expect_err("refused");
    let refusal = why(refusal);
    assert!(refusal.contains(expected), "{refusal}");
}

#[test]
fn an_answer_of_an_unknown_key_says_so() {
    let refusal = Identity::read(ASSERTION_SIGNED, &keys()[..1], &wanted());
    assert_eq!(refusal, Err(Refusal::Key));
}

const NAME: &str = ">ann</saml:NameID>";

/// What is around the assertion is not signed, and what is in it is.
#[rstest]
#[case::the_name(
    ASSERTION_SIGNED,
    NAME,
    ">eve</saml:NameID>",
    "changed after it was signed"
)]
#[case::the_name_in_a_response(
    RESPONSE_SIGNED,
    NAME,
    ">eve</saml:NameID>",
    "changed after it was signed"
)]
#[case::the_sum(
    ASSERTION_SIGNED,
    "<ds:DigestValue>",
    "<ds:DigestValue>AAAA",
    "changed after it was signed"
)]
#[case::the_signature(
    ASSERTION_SIGNED,
    "<ds:SignatureValue>",
    "<ds:SignatureValue>AAAA",
    "no key"
)]
#[case::what_is_signed(
    ASSERTION_SIGNED,
    "<ds:Transforms><ds:Transform ",
    "<ds:Transforms><ds:Transform a=\"b\" ",
    "no key"
)]
#[case::another_element(
    ASSERTION_SIGNED,
    "URI=\"#_as1\"",
    "URI=\"#_resp1\"",
    "of something else"
)]
#[case::all(ASSERTION_SIGNED, "URI=\"#_as1\"", "URI=\"\"", "of something else")]
#[case::no_reference(
    ASSERTION_SIGNED,
    "<ds:Reference URI=\"#_as1\">",
    "<ds:Reference/><ds:Reference URI=\"#_as1\">",
    "several Reference"
)]
#[case::an_old_sum(
    ASSERTION_SIGNED,
    "http://www.w3.org/2001/04/xmlenc#sha256",
    "http://www.w3.org/2000/09/xmldsig#sha1",
    "xmldsig#sha1"
)]
#[case::an_old_signature(
    ASSERTION_SIGNED,
    "http://www.w3.org/2001/04/xmldsig-more#rsa-sha256",
    "http://www.w3.org/2000/09/xmldsig#rsa-sha1",
    "xmldsig#rsa-sha1"
)]
#[case::a_transform(
    ASSERTION_SIGNED,
    "Transform Algorithm=\"http://www.w3.org/2001/10/xml-exc-c14n#\"",
    "Transform Algorithm=\"http://www.w3.org/TR/1999/REC-xslt-19991116\"",
    "REC-xslt"
)]
#[case::a_form(
    ASSERTION_SIGNED,
    "CanonicalizationMethod Algorithm=\"http://www.w3.org/2001/10/xml-exc-c14n#\"",
    "CanonicalizationMethod Algorithm=\"urn:other\"",
    "urn:other"
)]
#[case::an_id(ASSERTION_SIGNED, "ID=\"_resp1\"", "ID=\"_as1\"", "the same ID")]
#[case::a_failure(
    ASSERTION_SIGNED,
    "status:Success",
    "status:Requester",
    "the provider says"
)]
#[case::another_version(
    ASSERTION_SIGNED,
    "ID=\"_resp1\" Version=\"2.0\"",
    "ID=\"_resp1\" Version=\"1.1\"",
    "no SAML 2.0 Response"
)]
#[case::another_request(
    ASSERTION_SIGNED,
    "saml/acs\" InResponseTo=\"_request\"><",
    "saml/acs\" InResponseTo=\"_other\"><",
    "answers another request"
)]
#[case::another_address(
    ASSERTION_SIGNED,
    "Destination=\"http://localhost",
    "Destination=\"http://other",
    "Destination is another"
)]
#[case::another_issuer(
    ASSERTION_SIGNED,
    "acs\" InResponseTo=\"_request\"><saml:Issuer>http://idp",
    "acs\" InResponseTo=\"_request\"><saml:Issuer>http://other",
    "Issuer is not"
)]
#[case::encrypted(
    ASSERTION_SIGNED,
    "<samlp:Status>",
    "<saml:EncryptedAssertion/><samlp:Status>",
    "is encrypted"
)]
fn a_changed_answer_is_refused(
    #[case] text: &str,
    #[case] from: &str,
    #[case] to: &str,
    #[case] expected: &str,
) {
    let changed = text.replacen(from, to, 1);
    assert_ne!(changed, text);
    let refusal = Identity::read(&changed, &keys(), &wanted()).expect_err("refused");
    let refusal = why(refusal);
    assert!(refusal.contains(expected), "{refusal}");
}

/// Signature wrapping: a second assertion, for somebody else, beside, around or inside of the signed one.
#[rstest]
#[case::before("<saml:Assertion ", "{eve}<saml:Assertion ", "several Assertion")]
#[case::after("</samlp:Response>", "{eve}</samlp:Response>", "several Assertion")]
#[case::elsewhere(
    "<samlp:Status>",
    "<samlp:Extensions>{eve}</samlp:Extensions><samlp:Status>",
    "several assertions"
)]
#[case::in_the_signature(
    "</ds:Signature>",
    "<ds:Object>{eve}</ds:Object></ds:Signature>",
    "several assertions"
)]
#[case::another_namespace("<samlp:Status>", "<Assertion/><samlp:Status>", "several assertions")]
fn an_assertion_beside_the_signed_one_is_refused(
    #[case] from: &str,
    #[case] to: &str,
    #[case] expected: &str,
) {
    let start = ASSERTION_SIGNED.find("<saml:Assertion ").expect("a start");
    let end = ASSERTION_SIGNED.find("</samlp:Response>").expect("an end");
    let eve = ASSERTION_SIGNED[start..end]
        .replace(NAME, ">eve</saml:NameID>")
        .replace("_as1", "_as2");
    let changed = ASSERTION_SIGNED.replacen(from, &to.replace("{eve}", &eve), 1);
    let refusal = Identity::read(&changed, &keys(), &wanted()).expect_err("refused");
    let refusal = why(refusal);
    assert!(refusal.contains(expected), "{refusal}");
}

/// The signed assertion inside of one that is not.
#[test]
fn a_signature_of_something_inside_does_not_count() {
    let start = ASSERTION_SIGNED.find("<saml:Assertion ").expect("a start");
    let end = ASSERTION_SIGNED.find("</samlp:Response>").expect("an end");
    let signed = &ASSERTION_SIGNED[start..end];
    let own = include_str!("tests/unsigned.xml").replace("_as1", "_as2");
    let hidden = signed.replace("saml:Assertion", "saml:Other");
    let changed = own.replacen("<saml:Subject>", &format!("{hidden}<saml:Subject>"), 1);
    let refusal = Identity::read(&changed, &keys(), &wanted()).expect_err("refused");
    assert_eq!(why(refusal), "it is not signed");

    let more = ASSERTION_SIGNED.replacen(
        "<samlp:Status>",
        "<ds:Signature xmlns:ds=\"http://www.w3.org/2000/09/xmldsig#\"/><samlp:Status>",
        1,
    );
    let refusal = Identity::read(&more, &keys(), &wanted()).expect_err("refused");
    assert_eq!(why(refusal), "SignedInfo is missing");
    let more = more
        .replacen("<ds:Signature ", "<samlp:Extensions><ds:Signature ", 1)
        .replacen("/><samlp:Status>", "/></samlp:Extensions><samlp:Status>", 1);
    let refusal = Identity::read(&more, &keys(), &wanted()).expect_err("refused");
    assert_eq!(why(refusal), "it has a signature in an unknown place");
}

/// The clocks may be three minutes apart, as with the plugin.
#[rstest]
#[case::now(0, true)]
#[case::three_minutes_early(-4 * MINUTE, true)]
#[case::earlier(-4 * MINUTE - 1, false)]
#[case::three_minutes_late(8 * MINUTE - 1, true)]
#[case::later(8 * MINUTE, false)]
fn an_answer_counts_for_its_time(#[case] after: i64, #[case] expected: bool) {
    let wanted = Wanted {
        now: NOON + after,
        ..wanted()
    };
    let found = Identity::read(ASSERTION_SIGNED, &keys(), &wanted);
    assert_eq!(found.is_ok(), expected, "{found:?}");
}

#[rstest]
#[case::another_service(Wanted { audience: "other", ..wanted() }, "Audience is not")]
#[case::another_provider(Wanted { issuer: "http://other.example", ..wanted() }, "Issuer is not")]
#[case::another_address(Wanted { address: "http://other", ..wanted() }, "Destination is another")]
#[case::another_request(Wanted { request: Some("_other"), ..wanted() }, "answers another request")]
#[case::no_request(Wanted { request: None, ..wanted() }, "answers another request")]
fn an_answer_for_someone_else_is_refused(#[case] wanted: Wanted<'_>, #[case] expected: &str) {
    let refusal = Identity::read(ASSERTION_SIGNED, &keys(), &wanted).expect_err("refused");
    let refusal = why(refusal);
    assert!(refusal.contains(expected), "{refusal}");
}

#[test]
fn an_answer_to_no_request_may_come() {
    let started_there = Wanted {
        request: None,
        ..wanted()
    };
    let user = signed(&started_there, str::to_owned).expect("a user");
    assert_eq!((user.name.as_str(), user.ends), ("ann", None));

    // The request that it answers cannot be cut away: the assertion names it too.
    let cut = ASSERTION_SIGNED.replacen(" InResponseTo=\"_request\"", "", 1);
    let refusal = Identity::read(&cut, &keys(), &started_there).expect_err("refused");
    assert!(why(refusal).starts_with("no SubjectConfirmation"));
}

/// What a provider may sign and leave out, and what it may not.
#[rstest]
#[case::no_name(">ann<", "> <", Some("NameID is empty"))]
#[case::no_destination(
    " Destination=\"http://localhost:5601/_opendistro/_security/saml/acs\"",
    "",
    None
)]
#[case::no_status("samlp:StatusCode", "samlp:Other", Some("StatusCode is missing"))]
#[case::no_audience(
    "<saml:AudienceRestriction><saml:Audience>edgewit-sp</saml:Audience></saml:AudienceRestriction>",
    "",
    Some("Audience is not")
)]
#[case::one_of_two_audiences(
    "<saml:Audience>",
    "<saml:Audience>other</saml:Audience><saml:Audience>",
    None
)]
#[case::two_restrictions(
    "</saml:Conditions>",
    "<saml:AudienceRestriction><saml:Audience>other</saml:Audience></saml:AudienceRestriction></saml:Conditions>",
    Some("Audience is not")
)]
#[case::no_conditions("saml:Conditions", "saml:Other", Some("Conditions is missing"))]
#[case::over_for_the_service(
    "NotBefore=\"2026-01-31T12:00:00Z\" NotOnOrAfter=\"2026-01-31T12:05:00Z\"",
    "NotOnOrAfter=\"2026-01-31T11:57:00Z\"",
    Some("too old")
)]
#[case::no_date(
    "NotBefore=\"2026-01-31T12:00:00Z\"",
    "NotBefore=\"soon\"",
    Some("NotBefore is no time")
)]
#[case::another_way("cm:bearer", "cm:holder-of-key", Some("no SubjectConfirmation"))]
#[case::no_recipient(
    " Recipient=\"http://localhost:5601/_opendistro/_security/saml/acs\"",
    "",
    Some("no SubjectConfirmation")
)]
#[case::no_end(
    " NotOnOrAfter=\"2026-01-31T12:05:00Z\" Recipient",
    " Recipient",
    Some("no SubjectConfirmation")
)]
#[case::over_for_the_user(
    "NotOnOrAfter=\"2026-01-31T12:05:00Z\" Recipient",
    "NotOnOrAfter=\"2026-01-31T11:57:00Z\" Recipient",
    Some("no SubjectConfirmation")
)]
#[case::no_request_inside(
    "SubjectConfirmationData InResponseTo=\"_request\"",
    "SubjectConfirmationData",
    None
)]
#[case::a_second_confirmation(
    "<saml:SubjectConfirmation ",
    "<saml:SubjectConfirmation></saml:SubjectConfirmation><saml:SubjectConfirmation ",
    None
)]
#[case::over_there(
    "SessionIndex=\"_session\"",
    "SessionIndex=\"_session\" SessionNotOnOrAfter=\"2026-01-31T11:57:00Z\"",
    Some("session at the provider has ended")
)]
#[case::nearly_over_there(
    "SessionIndex=\"_session\"",
    "SessionIndex=\"_session\" SessionNotOnOrAfter=\"2026-01-31T11:57:01Z\"",
    None
)]
#[case::a_role_list_twice("Name=\"mail\"", "Name=\"roles\"", Some("the attribute [roles] twice"))]
fn a_signed_answer_must_say_enough(
    #[case] from: &str,
    #[case] to: &str,
    #[case] expected: Option<&str>,
) {
    let found = signed(&wanted(), |text| {
        let changed = text.replace(from, to);
        assert!(changed != text && changed.contains(SIGNATURE));
        changed
    });
    match (found, expected) {
        (Ok(user), None) => assert_eq!(user.values("roles"), ["ops", "dev"]),
        (Err(why), Some(expected)) => assert!(why.contains(expected), "{why}"),
        (found, _) => panic!("{found:?}"),
    }
}
