use std::time::Duration;

use edgewit_testkit_kafka::{Broker, Certificates, Doors, Users};
use rstest::rstest;

use super::*;
use crate::{At, Consumer, Error, Source};

const HERE: &str = "127.0.0.1";

fn signs_in(mechanism: Mechanism, password: &str) -> SignIn {
    SignIn {
        mechanism,
        user: "a=b,c".to_owned(),
        password: password.to_owned(),
    }
}

fn users() -> Users {
    Users::from([("a=b,c".to_owned(), "changeme".to_owned())])
}

fn trusts(certificates: &Certificates) -> Tls {
    Tls {
        trusted: Some(certificates.authority.clone()),
        own: None,
    }
}

/// The first message of a broker behind `doors`, for a reader with `security`.
async fn read(doors: Doors, security: Security) -> Result<String, Error> {
    let broker = Broker::behind(doors);
    broker.topic("logs", 1);
    broker.send("logs", 0, &["a"]);
    let source = Source {
        servers: vec![broker.address()],
        topic: "logs".to_owned(),
        partition: 0,
        client_id: "reader".to_owned(),
        security,
        only_committed: false,
    };
    let mut consumer = Consumer::connect(&source).await?;
    let first = consumer.offset(At::Earliest).await?;
    let fetched = consumer.fetch(first, Duration::from_millis(50)).await?;
    let value = fetched.records[0].value.clone().unwrap();
    Ok(String::from_utf8(value.to_vec()).unwrap())
}

#[rstest]
#[case::plain(Mechanism::Plain)]
#[case::scram_256(Mechanism::ScramSha256)]
#[case::scram_512(Mechanism::ScramSha512)]
#[tokio::test]
async fn signs_in_with_the_password(#[case] mechanism: Mechanism) {
    let doors = || Doors {
        users: Some(users()),
        ..Doors::default()
    };
    let with = |password| Security {
        tls: None,
        sign_in: Some(signs_in(mechanism, password)),
    };

    assert_eq!(read(doors(), with("changeme")).await.unwrap(), "a");
    let refused = read(doors(), with("guess")).await.unwrap_err().to_string();
    assert!(refused.ends_with(": Authentication failed"), "{refused}");
}

#[tokio::test]
async fn reads_over_tls_from_a_broker_that_it_trusts() {
    let certificates = Certificates::of(HERE);
    let doors = Doors {
        tls: Some(certificates.clone()),
        users: Some(users()),
        ..Doors::default()
    };
    let security = Security {
        tls: Some(trusts(&certificates)),
        sign_in: Some(signs_in(Mechanism::Plain, "changeme")),
    };
    assert_eq!(read(doors, security).await.unwrap(), "a");
}

#[rstest]
#[case::signed_by_another(HERE, Some(Certificates::of(HERE)), "BadSignature")]
#[case::unknown_to_the_system(HERE, None, "UnknownIssuer")]
#[case::for_another_host("127.0.0.2", None, "not valid for name")]
#[tokio::test]
async fn leaves_a_broker_that_it_cannot_trust(
    #[case] host: &str,
    #[case] trusted: Option<Certificates>,
    #[case] expected: &str,
) {
    let certificates = Certificates::of(host);
    let tls = match &trusted {
        Some(trusted) => trusts(trusted),
        None if host == HERE => Tls::default(),
        None => trusts(&certificates),
    };
    let doors = Doors {
        tls: Some(certificates),
        ..Doors::default()
    };
    let security = Security {
        tls: Some(tls),
        sign_in: None,
    };
    let refused = read(doors, security).await.unwrap_err().to_string();
    assert!(refused.contains(expected), "{refused}");
}

#[tokio::test]
async fn shows_its_own_certificate_to_a_broker_that_asks() {
    let certificates = Certificates::of(HERE);
    let doors = || Doors {
        tls: Some(certificates.clone()),
        asks_for_certificates: true,
        users: None,
    };
    let with = |own| Security {
        tls: Some(Tls {
            own,
            ..trusts(&certificates)
        }),
        sign_in: None,
    };
    let own = Identity {
        // As in a setting, on one line.
        chain: certificates.client.replace('\n', " "),
        key: certificates.client_key.replace('\n', " "),
    };

    assert_eq!(read(doors(), with(Some(own))).await.unwrap(), "a");
    assert!(read(doors(), with(None)).await.is_err());
}

#[rstest]
#[case::trusted(Some("x"), None, "the trusted certificate is not PEM")]
#[case::chain(None, Some(("", "")), "the client's certificate is not PEM")]
#[case::locked(
    None,
    Some(("-----BEGIN CERTIFICATE-----AQ==-----END CERTIFICATE-----", "-----BEGIN ENCRYPTED PRIVATE KEY-----")),
    "a private key with a password is not supported"
)]
#[case::key(
    None,
    Some(("-----BEGIN CERTIFICATE-----AQ==-----END CERTIFICATE-----", "secret")),
    "the client's private key is not PEM"
)]
#[tokio::test]
async fn says_which_certificate_is_wrong(
    #[case] trusted: Option<&str>,
    #[case] own: Option<(&str, &str)>,
    #[case] expected: &str,
) {
    let own = own.map(|(chain, key)| Identity {
        chain: chain.to_owned(),
        key: key.to_owned(),
    });
    let tls = Tls {
        trusted: trusted.map(str::to_owned),
        own,
    };
    let security = Security {
        tls: Some(tls),
        sign_in: None,
    };
    let refused = read(Doors::default(), security).await.unwrap_err();
    assert_eq!(refused.to_string(), expected);
}

#[test]
fn secrets_are_not_printed() {
    let security = Security {
        tls: Some(Tls {
            trusted: None,
            own: Some(Identity {
                chain: String::new(),
                key: "changeme".to_owned(),
            }),
        }),
        sign_in: Some(signs_in(Mechanism::Plain, "changeme")),
    };
    let printed = format!("{security:?}");
    assert!(!printed.contains("changeme"), "{printed}");
    assert!(printed.contains("a=b,c"), "{printed}");
    assert!(printed.contains("Identity"), "{printed}");
}
