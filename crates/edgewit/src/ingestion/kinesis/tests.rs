use rstest::rstest;

use super::*;

fn source(region: &str, endpoint: Option<&str>) -> Source {
    Source {
        stream: "s".to_owned(),
        region: region.to_owned(),
        credentials: Credentials {
            access_key: "AKIDEXAMPLE".to_owned(),
            secret_key: "changeme".to_owned(),
            session_token: None,
        },
        endpoint: endpoint.map(str::to_owned),
    }
}

#[rstest]
#[case::region("eu-north-1", None, "https://kinesis.eu-north-1.amazonaws.com/")]
#[case::china("cn-north-1", None, "https://kinesis.cn-north-1.amazonaws.com.cn/")]
#[case::endpoint("eu-north-1", Some("http://localhost:4566"), "http://localhost:4566/")]
fn the_service_is_where_the_index_says(
    #[case] region: &str,
    #[case] endpoint: Option<&str>,
    #[case] expected: &str,
) {
    assert_eq!(
        source(region, endpoint).url().unwrap().to_string(),
        expected
    );
}

#[rstest]
#[case::region("x.example/", None, "invalid region [x.example/]")]
#[case::no_scheme("r", Some("localhost:4566"), "invalid endpoint [localhost:4566]")]
#[case::no_host("r", Some("/a"), "invalid endpoint [/a]")]
#[case::no_url("r", Some("a b"), "invalid endpoint [a b]")]
fn an_address_that_is_none_is_refused(
    #[case] region: &str,
    #[case] endpoint: Option<&str>,
    #[case] expected: &str,
) {
    let refused = source(region, endpoint).url().unwrap_err();
    assert_eq!(refused.to_string(), expected);
}

#[rstest]
#[case::whole(1_700_000_000.0, 1_700_000_000_000)]
#[case::millis(1_700_000_000.123, 1_700_000_000_123)]
#[case::before(-5.0, 0)]
fn times(#[case] seconds: f64, #[case] expected: i64) {
    assert_eq!(millis(seconds), expected);
}

#[rstest]
#[case::plain(
    r#"{"__type":"ResourceNotFoundException","message":"no s"}"#,
    "status 400: ResourceNotFoundException: no s"
)]
#[case::with_its_service(
    r#"{"__type":"com.amazonaws.kinesis#AccessDeniedException","Message":"no"}"#,
    "status 400: AccessDeniedException: no"
)]
#[case::no_json("<html>", "status 400: : ")]
fn a_refusal_says_why(#[case] body: &str, #[case] expected: &str) {
    match refusal(400, body.as_bytes()) {
        Refusal::Other(why) => assert_eq!(why, expected),
        Refusal::Busy(_) | Refusal::Expired => panic!("no plain refusal"),
    }
}

#[test]
fn a_refusal_that_passes_is_known() {
    for name in BUSY {
        let body = json!({"__type": name, "message": "later"}).to_string();
        assert!(
            matches!(refusal(400, body.as_bytes()), Refusal::Busy(_)),
            "{name}"
        );
    }
    let expired = json!({"__type": EXPIRED}).to_string();
    assert!(matches!(refusal(400, expired.as_bytes()), Refusal::Expired));
}

#[test]
fn a_record_that_cannot_be_read_is_an_error() {
    let got = GotRecord {
        sequence_number: "1".to_owned(),
        approximate_arrival_timestamp: 1.0,
        data: "*".to_owned(),
    };
    let refused = Record::try_from(got).unwrap_err().to_string();
    assert!(refused.starts_with("a record cannot be read"), "{refused}");
}
