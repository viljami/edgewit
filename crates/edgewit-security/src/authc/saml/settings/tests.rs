use edgewit_testkit_saml::{DASHBOARDS, ISSUER, Provider, SERVICE};
use rstest::rstest;
use serde_json::json;

use super::*;

/// The least settings, with the metadata `metadata`.
pub fn settings(metadata: &str) -> Value {
    json!({
        "idp": {"metadata_content": metadata, "entity_id": ISSUER},
        "sp": {"entity_id": SERVICE},
        "kibana_url": DASHBOARDS,
        "exchange_key": "changeme-changeme-changeme-changeme",
    })
}

/// The domain with `value` at the JSON pointer `at` of the least settings.
pub fn with(settings: &Value, at: &str, value: Value, dir: &Path) -> Result<Saml, String> {
    let mut settings = settings.clone();
    let (parent, name) = at.rsplit_once('/').expect("a pointer");
    if !parent.is_empty() && settings.pointer(parent).is_none() {
        settings[&parent[1..]] = json!({});
    }
    settings.pointer_mut(parent).expect("a parent")[name] = value;
    let Value::Object(settings) = settings else {
        panic!("{settings}");
    };
    Saml::new(settings, dir)
}

#[rstest]
#[case::unknown("/kibana_uri", json!("x"), "unknown field `kibana_uri`")]
#[case::unknown_of_the_provider("/idp/metadata_uri", json!("x"), "idp: unknown field `metadata_uri`")]
#[case::unknown_of_the_service("/sp/entity", json!("x"), "unknown field `entity`")]
#[case::no_dashboards("/kibana_url", Value::Null, "kibana_url")]
#[case::no_service("/sp/entity_id", Value::Null, "entity_id")]
#[case::no_key("/exchange_key", Value::Null, "exchange_key")]
#[case::a_short_key("/exchange_key", json!("changeme-changeme-changeme-chan"), "exchange_key is shorter than 32 characters")]
#[case::another_provider("/idp/entity_id", json!("other"), "idp.metadata_content: it does not describe")]
#[case::no_metadata("/idp/metadata_content", Value::Null, "set one of idp.metadata_url")]
#[case::two("/idp/metadata_url", json!("https://idp.example"), "set one of idp.metadata_url")]
#[case::a_signer("/sp/signature_private_key", json!("changeme"), "sp.signature_private_key is no RSA key")]
#[case::no_file("/sp/signature_private_key_filepath", json!("none.pem"), "cannot read sp.signature_private_key_filepath /none/none.pem")]
#[case::an_expiry("/jwt/expiry", json!("NEVER"), "jwt.expiry [NEVER] is not AUTO, NOW or SESSION")]
#[case::an_offset("/jwt/expiry", json!("NOW + x"), "jwt.expiry [NOW + x] adds no number")]
fn settings_that_cannot_work_are_refused(
    #[case] at: &str,
    #[case] value: Value,
    #[case] why: &str,
) {
    let settings = settings(&Provider::generate().metadata());
    let refusal = with(&settings, at, value, Path::new("/none")).expect_err("refused");
    assert!(refusal.contains(why), "{refusal}");
}

#[test]
fn metadata_comes_from_a_file_or_an_address() {
    let provider = Provider::generate();
    let dir = tempfile::tempdir().expect("a directory");
    fs::write(dir.path().join("idp.xml"), provider.metadata()).expect("a file");
    let from = |name: &str, value: &str| {
        let mut settings = settings("");
        settings["idp"] = json!({
            "entity_id": ISSUER,
            "min_refresh_delay": 60,
            "pemtrustedcas_filepath": "ca.pem",
        });
        let saml = with(&settings, &format!("/idp/{name}"), json!(value), dir.path());
        saml.map(|saml| saml.metadata)
    };
    let expected = Idp::read(&provider.metadata(), ISSUER).expect("a provider");
    let file = from("metadata_file", "idp.xml").expect("metadata");
    assert!(matches!(file, Metadata::Known(idp) if idp == expected));

    let Ok(Metadata::At(source)) = from("metadata_url", "https://idp.example/meta") else {
        panic!("no address");
    };
    assert_eq!(source.address.server, "idp.example:443");
    assert_eq!(source.timeout, Duration::from_secs(5));
    let authority = dir.path().join("ca.pem");
    assert_eq!(source.tls.pemtrustedcas_filepath, Some(authority));
    assert_eq!(source.read(&provider.metadata()), Ok(expected));
    let refusal = from("metadata_url", "idp.example").expect_err("refused");
    assert!(refusal.contains("idp.metadata_url: "), "{refusal}");
}

#[rstest]
#[case(None, Expiry::Auto(3600))]
#[case(Some("AUTO+10"), Expiry::Auto(600))]
#[case(Some(" now + 5 "), Expiry::Now(300))]
#[case(Some("NOW"), Expiry::Now(3600))]
#[case(Some("SESSION"), Expiry::Session(0))]
#[case(Some("SESSION+1"), Expiry::Session(60))]
fn a_token_expires_as_the_plugin_says(#[case] text: Option<&str>, #[case] expected: Expiry) {
    assert_eq!(Expiry::read(text), Ok(expected));
}
