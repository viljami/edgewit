use rstest::rstest;

use super::*;

const REQUEST: Request<'static> = Request {
    id: "_id",
    at: "2026-01-31T12:00:00Z",
    to: "http://idp.example/sso?a=1&b=2",
    from: "edge\"wit",
};
const NAMESPACES: &str = r#"xmlns:samlp="urn:oasis:names:tc:SAML:2.0:protocol" xmlns:saml="urn:oasis:names:tc:SAML:2.0:assertion" ID="_id" Version="2.0" IssueInstant="2026-01-31T12:00:00Z" Destination="http://idp.example/sso?a=1&amp;b=2""#;

/// All but the order of the attributes is what the plugin writes.
#[rstest]
#[case::once(false, "")]
#[case::always(true, r#" ForceAuthn="true""#)]
fn a_request_to_sign_in_says_where_to_come_back(#[case] again: bool, #[case] expected: &str) {
    let expected = format!(
        r#"<samlp:AuthnRequest {NAMESPACES}{expected} ProtocolBinding="urn:oasis:names:tc:SAML:2.0:bindings:HTTP-POST" AssertionConsumerServiceURL="http://localhost/&lt;acs"><saml:Issuer>edge&quot;wit</saml:Issuer><samlp:NameIDPolicy Format="urn:oasis:names:tc:SAML:1.1:nameid-format:unspecified" AllowCreate="true"/></samlp:AuthnRequest>"#
    );
    assert_eq!(REQUEST.sign_in("http://localhost/<acs", again), expected);
}

#[rstest]
#[case::with_a_session(Some("_s&1"), "<samlp:SessionIndex>_s&amp;1</samlp:SessionIndex>")]
#[case::without(None, "")]
fn a_request_to_sign_out_names_the_user(#[case] session: Option<&str>, #[case] expected: &str) {
    let expected = format!(
        r"<samlp:LogoutRequest {NAMESPACES}><saml:Issuer>edge&quot;wit</saml:Issuer><saml:NameID>ann&lt;</saml:NameID>{expected}</samlp:LogoutRequest>"
    );
    assert_eq!(REQUEST.sign_out("ann<", session), expected);
}

/// Python's zlib reads both as DEFLATE.
#[test]
fn a_request_is_part_of_an_address() {
    assert_eq!(
        REQUEST.address("a>?", None),
        "http://idp.example/sso?a=1&b=2&SAMLRequest=AQMA%2FP9hPj8%3D"
    );
    let plain = Request {
        to: "http://idp.example/sso",
        ..REQUEST
    };
    assert_eq!(
        plain.address("", None),
        "http://idp.example/sso?SAMLRequest="
    );
}

#[test]
fn a_long_request_has_several_blocks() {
    let bytes = vec![7; 65_536];
    let blocks = deflated(&bytes);
    assert_eq!(blocks.len(), bytes.len() + 10);
    assert_eq!(blocks[..5], [0, 0xff, 0xff, 0, 0]);
    assert_eq!(blocks[65_540..], [1, 1, 0, 0xfe, 0xff, 7]);
}

#[rstest]
#[case::unknown(Some("RSA_SHA1"), "sp.signature_algorithm [RSA_SHA1] is not supported")]
#[case::no_key(None, "sp.signature_private_key is no RSA key")]
fn a_signer_without_a_key_is_refused(#[case] algorithm: Option<&str>, #[case] why: &str) {
    let refusal = Signer::new("changeme", algorithm).expect_err("refused");
    assert!(refusal.contains(why), "{refusal}");
}

/// What the provider checks (SAML Bindings §3.4.4.1): the signature is of the query up to the name of its algorithm.
#[test]
fn a_request_can_be_signed() {
    use ::rsa::{
        Generate as _, PrivateKey,
        pkcs1v15::{Signature, VerifyingKey},
        pkcs8::{EncodePrivateKey as _, LineEnding},
        sha2::{Sha256, Sha384, Sha512},
        signature::Verifier as _,
    };
    let key = PrivateKey::generate();
    let pem = key.to_pkcs8_pem(LineEnding::LF).expect("PEM");
    let public = key.to_public_key();
    for (algorithm, name) in [
        (None, "rsa-sha256"),
        (Some("RSA_SHA384"), "rsa-sha384"),
        (
            Some("http://www.w3.org/2001/04/xmldsig-more#rsa-sha512"),
            "rsa-sha512",
        ),
    ] {
        let signer = Signer::new(&pem, algorithm).expect("a signer");
        let shown = format!("{signer:?}");
        assert!(shown.contains(name) && shown.len() < 80, "{shown}");
        let address = REQUEST.address("a>?", Some(&signer));
        let (query, signature) = address.split_once("&Signature=").expect("a signature");
        let query = query
            .strip_prefix("http://idp.example/sso?a=1&b=2&")
            .expect("the address");
        let expected = format!(
            "SAMLRequest=AQMA%2FP9hPj8%3D&SigAlg=http%3A%2F%2Fwww.w3.org%2F2001%2F04%2Fxmldsig-more%23{name}"
        );
        assert_eq!(query, expected);
        let signature = signature
            .replace("%2B", "+")
            .replace("%2F", "/")
            .replace("%3D", "=");
        let signature = STANDARD.decode(signature).expect("base64");
        let signature = Signature::try_from(signature.as_slice()).expect("a signature");
        let (key, message) = (public.clone(), query.as_bytes());
        let is_right = match name {
            "rsa-sha256" => VerifyingKey::<Sha256>::new(key).verify(message, &signature),
            "rsa-sha384" => VerifyingKey::<Sha384>::new(key).verify(message, &signature),
            _ => VerifyingKey::<Sha512>::new(key).verify(message, &signature),
        };
        assert!(is_right.is_ok(), "{name}");
    }
}
