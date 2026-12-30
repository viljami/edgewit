use rstest::rstest;
use serde_json::{Map, Value, json};

use super::*;
use crate::{engine::index_from, error::told::told, render, settings::Update};

const PLAIN: &str = r#"org.apache.kafka.common.security.plain.PlainLoginModule required username="ada" password="changeme";"#;
const SCRAM: &str = r#"org.apache.kafka.common.security.scram.ScramLoginModule required username="ada" password="changeme";"#;
const PEM: &str = "-----BEGIN CERTIFICATE----- AQ== -----END CERTIFICATE-----";

/// The body of an index that reads a stream with these `params`.
fn body(params: &Value) -> Vec<u8> {
    let params = params.as_object().unwrap().iter();
    let params = params.map(|(name, value)| {
        let name = format!("index.ingestion_source.param.{name}");
        (name, value.clone())
    });
    let mut settings: Map<String, Value> = params.collect();
    settings.insert("index.ingestion_source.type".to_owned(), json!("kafka"));
    settings.insert("index.replication.type".to_owned(), json!("SEGMENT"));
    json!({"settings": settings}).to_string().into_bytes()
}

fn ingestion(params: &Value) -> Ingestion {
    let index = index_from("logs", &body(params)).unwrap();
    index.settings.ingestion
}

fn refusal(params: &Value) -> String {
    index_from("logs", &body(params)).map_or_else(|error| told(&error), |_| String::new())
}

#[rstest]
#[case::by_default(&json!({}), false, false)]
#[case::plaintext(&json!({"security.protocol": "PLAINTEXT"}), false, false)]
#[case::tls(&json!({"security.protocol": "ssl"}), true, false)]
#[case::sign_in(
    &json!({"security.protocol": "SASL_PLAINTEXT", "sasl.mechanism": "PLAIN", "sasl.jaas.config": PLAIN}), false, true
)]
#[case::both(
    &json!({"security.protocol": "SASL_SSL", "sasl.mechanism": "PLAIN", "sasl.jaas.config": PLAIN}), true, true
)]
fn the_protocol_says_what_is_used(
    #[case] params: &Value,
    #[case] tls: bool,
    #[case] sign_in: bool,
) {
    let ingestion = ingestion(params);
    let secure = ingestion.secure().ok().unwrap();
    assert_eq!(
        (secure.tls.is_some(), secure.sign_in.is_some()),
        (tls, sign_in)
    );
}

#[rstest]
#[case::plain("PLAIN", PLAIN)]
#[case::scram_256("SCRAM-SHA-256", SCRAM)]
#[case::scram_512("SCRAM-SHA-512", SCRAM)]
fn the_user_comes_from_the_login_module(#[case] mechanism: &str, #[case] login: &str) {
    let ingestion = ingestion(&json!({
        "security.protocol": "SASL_SSL", "sasl.mechanism": mechanism, "sasl.jaas.config": login,
    }));
    let sign_in = ingestion.secure().ok().unwrap().sign_in.unwrap();
    let said = (sign_in.mechanism, &*sign_in.user, &*sign_in.password);
    assert_eq!(said, (mechanism, "ada", "changeme"));
}

#[test]
fn certificates_come_as_they_are() {
    let ingestion = ingestion(&json!({
        "security.protocol": "SSL",
        "ssl.truststore.type": "PEM",
        "ssl.truststore.certificates": format!("{PEM}1"),
        "ssl.keystore.certificate.chain": format!("{PEM}2"),
        "ssl.keystore.key": format!("{PEM}3"),
    }));
    let tls = ingestion.secure().ok().unwrap().tls.unwrap();
    assert_eq!(tls.trusted, Some(&*format!("{PEM}1")));
    assert_eq!(tls.own, Some((&*format!("{PEM}2"), &*format!("{PEM}3"))));
}

#[rstest]
#[case::protocol("security.protocol", "TLS")]
#[case::mechanism("sasl.mechanism", "GSSAPI")]
#[case::module("sasl.jaas.config", "com.example.Other required;")]
#[case::path("ssl.truststore.location", "/etc/kafka/trust.jks")]
#[case::java_store("ssl.truststore.type", "JKS")]
#[case::any_host("ssl.endpoint.identification.algorithm", "")]
#[case::no_pem("ssl.keystore.key", "changeme")]
#[case::level("isolation.level", "read_all")]
#[case::providers("security.providers", "x")]
#[case::interceptor("interceptor.classes", "x")]
fn what_is_not_supported_is_refused(#[case] param: &str, #[case] value: &str) {
    let refused = refusal(&json!({param: value}));
    let expected = format!(
        "illegal_argument_exception Edgewit does not support this value of [index.ingestion_source.param.{param}]"
    );
    assert_eq!(refused, expected);
}

#[rstest]
#[case::no_mechanism(
    &json!({"security.protocol": "SASL_SSL", "sasl.jaas.config": PLAIN}),
    "[security.protocol] with SASL needs [sasl.mechanism]"
)]
#[case::another_module(
    &json!({"security.protocol": "SASL_SSL", "sasl.mechanism": "PLAIN", "sasl.jaas.config": SCRAM}),
    "[sasl.jaas.config] does not have the login module of [PLAIN]"
)]
#[case::key_alone(
    &json!({"security.protocol": "SSL", "ssl.keystore.key": PEM}),
    "[ssl.keystore.certificate.chain] and [ssl.keystore.key] go together"
)]
fn what_does_not_go_together_is_refused(#[case] params: &Value, #[case] expected: &str) {
    assert_eq!(
        refusal(params),
        format!("illegal_argument_exception {expected}")
    );
}

/// As one that is restored from a snapshot.
#[rstest]
#[case::password(
    &json!({"security.protocol": "SASL_SSL", "sasl.mechanism": "PLAIN"}),
    "[security.protocol] with SASL needs [sasl.jaas.config]"
)]
#[case::key(
    &json!({"security.protocol": "SSL", "ssl.keystore.certificate.chain": PEM}),
    "[ssl.keystore.certificate.chain] and [ssl.keystore.key] go together"
)]
fn an_index_without_its_secret_is_made_and_cannot_connect(
    #[case] params: &Value,
    #[case] expected: &str,
) {
    assert_eq!(ingestion(params).secure().err().unwrap(), expected);
}

#[test]
fn secrets_are_not_shown_and_stay() {
    let params = json!({
        "security.protocol": "SASL_SSL", "sasl.mechanism": "PLAIN", "sasl.jaas.config": PLAIN,
        "ssl.keystore.certificate.chain": PEM, "ssl.keystore.key": format!("{PEM}changeme"),
    });
    let index = index_from("logs", &body(&params)).unwrap();

    let shown = render::index(&index)["settings"]["index"]["ingestion_source"]["param"].clone();
    assert_eq!(shown["sasl"], json!({"mechanism": "PLAIN"}), "{shown}");
    assert_eq!(shown["ssl"]["keystore"]["certificate"]["chain"], PEM);
    assert!(!shown.to_string().contains("changeme"), "{shown}");

    let change = json!({"index.ingestion_source.param.sasl.jaas.config": SCRAM});
    let change = Update::from_body(change.to_string().as_bytes()).unwrap();
    assert_eq!(change.beside(&index).entries(), []);
}

#[rstest]
#[case::plain(r#"M required username="a" password="b";"#, Some(("a", "b")))]
#[case::any_order(" M  required\n password='b'  username = \"a\" ; ", Some(("a", "b")))]
#[case::escaped(r#"M required username="a\"b" password="c\\d;' ";"#, Some(("a\"b", "c\\d;' ")))]
#[case::no_end(r#"M required username="a" password="b""#, None)]
#[case::no_password(r#"M required username="a";"#, None)]
#[case::optional(r#"M optional username="a" password="b";"#, None)]
#[case::another_option(r#"M required username="a" password="b" tokenauth="true";"#, None)]
#[case::another_module(r#"Mx required username="a" password="b";"#, None)]
#[case::no_space(r#"M requiredusername="a" password="b";"#, None)]
#[case::no_quotes("M required username=a password=b;", None)]
#[case::open_quote(r#"M required username="a" password="b;"#, None)]
fn logins_are_read(#[case] text: &str, #[case] expected: Option<(&str, &str)>) {
    let login = Login::read(text, "M");
    let login = login.as_ref().map(|login| (&*login.user, &*login.password));
    assert_eq!(login, expected);
}
