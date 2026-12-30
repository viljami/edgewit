//! What `source.remote` accepts, what is shown of it, and the hosts it may lead to.

use std::net::IpAddr;

use edgewit_core::{
    error::{ErrorKind, IndexError},
    if_version::IfVersion,
    reindex::Routing,
};
use rstest::rstest;
use serde_json::{Map, Value, json};

use super::{Remote, Remotes, Request, connection::is_own};
use crate::config::reindex as config;

/// Obviously fake.
const PASSWORD: &str = "changeme-remote";

fn remote(host: &str) -> Remote {
    Remote::parse(&json!({"host": host})).expect("a remote")
}

fn request(remote: &Value, search: Value) -> Request {
    let search: Map<String, Value> = serde_json::from_value(search).expect("an object");
    Request {
        remote: Remote::parse(remote).expect("a remote"),
        indices: vec!["a".to_owned(), "b".to_owned()],
        search,
        scroll: "5m".to_owned(),
        size: 1000,
        max_docs: None,
        proceed: false,
        dest: "c".to_owned(),
        create: false,
        pipeline: None,
        routing: Routing::default(),
        versions: IfVersion::default(),
        script: None,
    }
}

async fn connect(allowlist: &[&str], host: &str) -> Result<(), IndexError> {
    let remotes = Remotes::new(&config::Reindex {
        remote: config::Remote {
            allowlist: allowlist.iter().map(ToString::to_string).collect(),
        },
        ssl: config::Ssl::default(),
    })
    .expect("the system's authorities");
    remotes.connect(&remote(host)).await.map(drop)
}

/// The descriptions of OpenSearch 3.10.1, from `GET /_tasks?actions=*reindex&detailed`.
#[rstest]
#[case::plain(
    json!({"host": "http://h.example:9200"}),
    json!({}),
    r#"reindex from [host=h.example port=9200 query={"match_all":{}}][a, b] to [c]"#
)]
#[case::all(
    json!({"host": "https://h.example:443/search", "username": "u", "password": PASSWORD}),
    json!({"query": {"term": {"n": 1}}}),
    r#"reindex from [scheme=https host=h.example port=443 pathPrefix=/search query={"term":{"n":1}} username=u password=<<>>][a, b] to [c]"#
)]
fn a_task_is_described_without_the_password(
    #[case] remote: Value,
    #[case] search: Value,
    #[case] description: &str,
) {
    assert_eq!(request(&remote, search).to_string(), description);
}

#[test]
fn neither_the_password_nor_a_header_is_in_the_debug_output() {
    let request = request(
        &json!({"host": "http://h.example:9200", "username": "u", "password": PASSWORD,
            "headers": {"x-token": "test-token"}}),
        json!({}),
    );
    let shown = format!("{request:?}");
    let login = request.remote.headers["authorization"]
        .to_str()
        .expect("text");
    for secret in [PASSWORD, "test-token", login] {
        assert!(!shown.contains(secret), "{shown}");
    }
}

#[rstest]
#[case::login_in_the_host(json!({"host": format!("http://u:{PASSWORD}@h.example:9200")}))]
#[case::number(json!({"host": "http://h.example:9200", "username": "u", "password": 73_510}))]
#[case::header(json!({"host": "http://h.example:9200", "headers": {"x-token": "73510\n"}}))]
#[case::headers(json!({"host": "http://h.example:9200", "headers": "73510"}))]
fn an_error_does_not_repeat_a_secret(#[case] remote: Value) {
    let error = Remote::parse(&remote).expect_err("refused").reason;
    assert!(
        !error.contains(PASSWORD) && !error.contains("73510"),
        "{error}"
    );
}

#[rstest]
#[case::host("Host")]
#[case::length("content-length")]
#[case::encoding("Transfer-Encoding")]
fn a_header_cannot_redirect_a_request(#[case] name: &str) {
    let remote = json!({"host": "http://h.example:9200", "headers": {name: "x"}});
    let error = Remote::parse(&remote).expect_err("refused").reason;
    assert_eq!(error, format!("[headers] cannot hold the header [{name}]"));
}

#[rstest]
#[case::exact(&["127.0.0.1:9200"], "http://127.0.0.1:9200")]
#[case::any_port(&["other:1", "127.0.0.1:*"], "http://127.0.0.1:9201")]
#[case::localhost(&["localhost:*"], "http://localhost:9200")]
#[case::name_whose_address_is_allowed(&["LOCALHOST:*", "127.0.0.1:*", "[::1]:*"], "http://LOCALHOST:9200")]
#[tokio::test]
async fn an_allowed_host_is_reached(#[case] allowlist: &[&str], #[case] host: &str) {
    connect(allowlist, host).await.expect("allowed");
}

#[rstest]
#[case::empty(&[], "http://127.0.0.1:9200")]
#[case::other_port(&["127.0.0.1:9201"], "http://127.0.0.1:9200")]
#[case::prefix(&["127.0.0.1:92"], "http://127.0.0.1:9200")]
#[case::name(&["127.0.0.1:*"], "http://localhost:9200")]
#[tokio::test]
async fn a_host_that_is_not_on_the_list_is_refused(#[case] allowlist: &[&str], #[case] host: &str) {
    let error = connect(allowlist, host).await.expect_err("refused");
    let address = host.trim_start_matches("http://");
    assert_eq!(error.kind, ErrorKind::IllegalArgumentException);
    assert_eq!(
        error.reason,
        format!("[{address}] not allowlisted in reindex.remote.allowlist")
    );
}

/// A name the list allows may come to point at this machine: its address is checked too.
#[tokio::test]
async fn an_allowed_name_does_not_lead_to_this_machine() {
    let error = connect(&["LOCALHOST:*"], "http://LOCALHOST:9200")
        .await
        .expect_err("refused");
    let error = error.reason;
    assert!(
        error.starts_with("[LOCALHOST:9200] is the address ["),
        "{error}"
    );
}

#[rstest]
#[case::loopback("127.8.0.1", true)]
#[case::loopback_v6("::1", true)]
#[case::mapped("::ffff:127.0.0.1", true)]
#[case::metadata("169.254.169.254", true)]
#[case::link_v6("fe80::1", true)]
#[case::unspecified("0.0.0.0", true)]
#[case::private("10.0.0.7", false)]
#[case::public("192.0.2.1", false)]
fn addresses_of_this_machine_and_its_link(#[case] ip: IpAddr, #[case] own: bool) {
    assert_eq!(is_own(ip), own);
}
