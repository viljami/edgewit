use edgewit_testkit_saml::{ISSUER, Provider};
use rstest::rstest;

use super::*;

const LOGOUT: &str = r#"<md:SingleLogoutService Binding="urn:oasis:names:tc:SAML:2.0:bindings:HTTP-Redirect" Location="http://idp.example/slo"/>"#;

fn key(provider: &Provider) -> Key {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let der = STANDARD.decode(&provider.certificate).expect("base64");
    Key::from_certificate(&der).expect("a key")
}

#[test]
fn a_provider_says_where_users_sign_in_and_with_which_keys() {
    let provider = Provider::generate();
    let expected = Idp {
        entity_id: ISSUER.to_owned(),
        sign_in: "http://idp.example/sso".to_owned(),
        sign_out: Some("http://idp.example/slo".to_owned()),
        keys: vec![key(&provider)],
    };
    let text = provider.metadata();
    assert_eq!(Idp::read(&text, ISSUER), Ok(expected.clone()));

    // Among others, with a key for all uses, and one that signs nothing.
    let other = Provider::generate();
    let descriptor = |usage: &str| {
        format!(
            r#"<md:KeyDescriptor{usage}><ds:KeyInfo xmlns:ds="http://www.w3.org/2000/09/xmldsig#"><ds:X509Data><ds:X509Certificate>{}</ds:X509Certificate></ds:X509Data></ds:KeyInfo></md:KeyDescriptor><md:Single"#,
            other.certificate
        )
    };
    let several = |usage: &str| {
        let own = text.replacen("<md:Single", &descriptor(usage), 1);
        let someone = text.replace(ISSUER, "http://other.example");
        let list = format!(
            r#"<md:EntitiesDescriptor xmlns:md="{NAMESPACE}">{someone}{own}</md:EntitiesDescriptor>"#
        );
        Idp::read(&list, ISSUER)
    };
    let encrypts = several(r#" use="encryption""#).expect("a provider");
    assert_eq!(encrypts, expected);
    let both = several("").expect("a provider");
    assert_eq!(both.keys, [key(&provider), key(&other)]);
}

#[test]
fn a_provider_may_have_no_way_to_sign_out() {
    let text = Provider::generate().metadata().replace(LOGOUT, "");
    let idp = Idp::read(&text, ISSUER).expect("a provider");
    assert_eq!(idp.sign_out, None);
}

#[rstest]
#[case::another_provider("idp.example/meta", "other.example", "does not describe idp.entity_id")]
#[case::no_provider("IDPSSO", "SPSSO", "IDPSSODescriptor is missing")]
#[case::no_key("use=\"signing\"", "use=\"encryption\"", "no signing certificate")]
#[case::no_certificate("X509Certificate>", "X509CRL>", "no signing certificate")]
#[case::no_redirect(
    "HTTP-Redirect\" Location=\"http://idp.example/sso\"",
    "SOAP\" Location=\"http://idp.example/sso\"",
    "no SingleSignOnService"
)]
#[case::no_web_address(
    "http://idp.example/sso",
    "javascript:x",
    "SingleSignOnService is no web address"
)]
#[case::a_quote(
    "http://idp.example/slo",
    "https://idp.example/&quot;",
    "SingleLogoutService is no web address"
)]
#[case::a_space(
    "http://idp.example/slo",
    "https://idp.example/ a",
    "SingleLogoutService is no web address"
)]
fn metadata_without_what_is_needed_is_refused(
    #[case] from: &str,
    #[case] to: &str,
    #[case] why: &str,
) {
    let text = Provider::generate().metadata().replace(from, to);
    let refusal = Idp::read(&text, ISSUER).expect_err("refused");
    assert!(refusal.contains(why), "{refusal}");
}
