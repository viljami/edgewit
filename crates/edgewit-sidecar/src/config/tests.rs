use std::{collections::HashMap, time::Duration};

use rstest::rstest;

use super::*;

fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let map: HashMap<String, String> = pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect();
    move |name: &str| map.get(name).cloned()
}

#[test]
fn the_sink_has_defaults_below_one_bulk_batch() {
    let sink = Sink::from_env(&env(&[("EDGEWIT_INDEX", "logs")])).unwrap();
    assert_eq!(
        sink,
        Sink {
            url: "http://127.0.0.1:9200".to_owned(),
            index: "logs".to_owned(),
            token: None,
            batch: Batch {
                docs: 500,
                bytes: 4 << 20,
                wait: Duration::from_millis(500),
            },
        }
    );
}

#[test]
fn the_sink_reads_every_variable() {
    let sink = Sink::from_env(&env(&[
        ("EDGEWIT_URL", "http://edgewit:9200/"),
        ("EDGEWIT_INDEX", "logs"),
        ("EDGEWIT_AUTH_TOKEN", "test-token"),
        ("SIDECAR_BATCH_DOCS", "1000"),
        ("SIDECAR_BATCH_BYTES", "1024"),
        ("SIDECAR_BATCH_WAIT_MS", "50"),
    ]))
    .unwrap();
    assert_eq!(sink.url, "http://edgewit:9200");
    assert_eq!(sink.token.as_deref(), Some("test-token"));
    assert_eq!(
        sink.batch,
        Batch {
            docs: 1000,
            bytes: 1024,
            wait: Duration::from_millis(50),
        }
    );
}

#[test]
fn a_token_comes_from_a_file_without_its_newline() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("token");
    std::fs::write(&path, "test-token\n").unwrap();
    let path = path.to_str().unwrap();
    let sink = Sink::from_env(&env(&[
        ("EDGEWIT_INDEX", "logs"),
        ("EDGEWIT_AUTH_TOKEN_FILE", path),
    ]))
    .unwrap();
    assert_eq!(sink.token.as_deref(), Some("test-token"));
}

#[rstest]
#[case::no_index(&[], "EDGEWIT_INDEX is required")]
#[case::empty_index(&[("EDGEWIT_INDEX", "")], "EDGEWIT_INDEX is required")]
#[case::https(
    &[("EDGEWIT_INDEX", "logs"), ("EDGEWIT_URL", "https://edgewit:9200")],
    "EDGEWIT_URL: https://edgewit:9200: HTTPS is not supported by the sidecar yet; reach Edgewit over http://"
)]
#[case::no_scheme(
    &[("EDGEWIT_INDEX", "logs"), ("EDGEWIT_URL", "edgewit:9200")],
    "EDGEWIT_URL: edgewit:9200: expected http://host:port without a path"
)]
#[case::path(
    &[("EDGEWIT_INDEX", "logs"), ("EDGEWIT_URL", "http://edgewit:9200/logs")],
    "EDGEWIT_URL: http://edgewit:9200/logs: expected http://host:port without a path"
)]
#[case::too_many_docs(
    &[("EDGEWIT_INDEX", "logs"), ("SIDECAR_BATCH_DOCS", "1001")],
    "SIDECAR_BATCH_DOCS: 1001: expected a whole number from 1 to 1000"
)]
#[case::zero_docs(
    &[("EDGEWIT_INDEX", "logs"), ("SIDECAR_BATCH_DOCS", "0")],
    "SIDECAR_BATCH_DOCS: 0: expected a whole number from 1 to 1000"
)]
#[case::too_many_bytes(
    &[("EDGEWIT_INDEX", "logs"), ("SIDECAR_BATCH_BYTES", "4194305")],
    "SIDECAR_BATCH_BYTES: 4194305: expected a whole number from 1 to 4194304"
)]
#[case::wait_not_a_number(
    &[("EDGEWIT_INDEX", "logs"), ("SIDECAR_BATCH_WAIT_MS", "1s")],
    "SIDECAR_BATCH_WAIT_MS: 1s: expected a whole number from 1 to 60000"
)]
#[case::missing_token_file(
    &[("EDGEWIT_INDEX", "logs"), ("EDGEWIT_AUTH_TOKEN_FILE", "/nonexistent/token")],
    "EDGEWIT_AUTH_TOKEN_FILE: /nonexistent/token: No such file or directory (os error 2)"
)]
fn a_bad_sink_is_refused(#[case] pairs: &[(&str, &str)], #[case] error: &str) {
    assert_eq!(Sink::from_env(&env(pairs)), Err(error.to_owned()));
}

#[test]
fn nats_has_defaults_but_the_stream() {
    assert_eq!(
        Nats::from_env(&env(&[("NATS_STREAM", "EVENTS")])).unwrap(),
        Nats {
            url: "nats://127.0.0.1:4222".to_owned(),
            stream: "EVENTS".to_owned(),
            consumer: "edgewit".to_owned(),
            filter_subject: None,
        }
    );
    assert_eq!(
        Nats::from_env(&env(&[])),
        Err("NATS_STREAM is required".to_owned())
    );
}

#[test]
fn iggy_needs_a_password_a_stream_and_a_topic() {
    let full = [
        ("IGGY_PASSWORD", "changeme"),
        ("IGGY_STREAM", "events"),
        ("IGGY_TOPIC", "logs"),
    ];
    assert_eq!(
        Iggy::from_env(&env(&full)).unwrap(),
        Iggy {
            address: "127.0.0.1:8090".to_owned(),
            username: "iggy".to_owned(),
            password: "changeme".to_owned(),
            stream: "events".to_owned(),
            topic: "logs".to_owned(),
            consumer: "edgewit".to_owned(),
        }
    );
    assert_eq!(
        Iggy::from_env(&env(&full[1..])),
        Err("IGGY_PASSWORD or IGGY_PASSWORD_FILE is required".to_owned())
    );
    assert_eq!(
        Iggy::from_env(&env(&[full[0], full[1]])),
        Err("IGGY_TOPIC is required".to_owned())
    );
}
