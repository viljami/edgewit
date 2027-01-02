use rstest::rstest;

use super::*;

#[test]
fn a_message_of_kafka_says_what_comes_after_it() {
    let record = Record::from(edgewit_kafka::Record {
        offset: 7,
        timestamp: 1000,
        value: None,
    });
    assert_eq!(record.number, "7");
    assert_eq!(record.next, Next::Offset(8));
}

#[rstest]
#[case("PLAIN", Mechanism::Plain)]
#[case("SCRAM-SHA-256", Mechanism::ScramSha256)]
#[case("SCRAM-SHA-512", Mechanism::ScramSha512)]
fn kafka_signs_in_by_a_mechanism(#[case] name: &str, #[case] expected: Mechanism) {
    let sign_in = edgewit_core::settings::ingestion::secure::SignIn {
        mechanism: name,
        user: "edge".to_owned(),
        password: "changeme".to_owned(),
    };
    let security = security(Secure {
        tls: None,
        sign_in: Some(sign_in),
    });
    let mechanism = security.sign_in.map(|sign_in| sign_in.mechanism);
    assert_eq!(mechanism, Some(expected));
}
