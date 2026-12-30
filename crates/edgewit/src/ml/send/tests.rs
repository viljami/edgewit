//! Calls of servers of this process.

use std::sync::{Arc, Mutex};

use axum::{Router, response::IntoResponse as _};
use edgewit_objectstore::s3::sign::{Signed, authorization_for, sha256_hex};
use rstest::{fixture, rstest};
use serde_json::{Value, json};
use tokio::net::TcpListener;

use super::*;
use crate::config;

/// The requests that a server got: the path, the headers and the body.
type Heard = Arc<Mutex<Vec<(String, HeaderMap, String)>>>;

/// A model server, and a cluster that trusts it.
struct World {
    ml: Ml,
    settings: Store,
    port: u16,
    heard: Heard,
}

/// `/busy` is busy for two requests, `/throttled` says so as AWS does, `/moved` leads elsewhere, `/slow` never answers.
#[fixture]
async fn world() -> World {
    let heard = Heard::default();
    let kept = Arc::clone(&heard);
    let app = Router::new().fallback(move |request: axum::extract::Request| async move {
        let (parts, body) = request.into_parts();
        let body = axum::body::to_bytes(body, 1 << 20).await.expect("a body");
        let path = parts.uri.to_string();
        let count = {
            let mut kept = kept.lock().expect("a lock");
            let body = String::from_utf8_lossy(&body).into_owned();
            kept.push((path.clone(), parts.headers, body));
            kept.len()
        };
        let answer = json!({"count": count}).to_string();
        match path.as_str() {
            "/busy" if count < 3 => (StatusCode::TOO_MANY_REQUESTS, answer).into_response(),
            "/throttled" if count < 2 => {
                let named = [(AWS_ERROR, "ThrottlingException:http://a.example/")];
                (StatusCode::BAD_REQUEST, named, answer).into_response()
            }
            "/moved" => (StatusCode::FOUND, [("location", "/")], answer).into_response(),
            "/slow" => std::future::pending().await,
            _ => answer.into_response(),
        }
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("an address").port();
    tokio::spawn(async move { axum::serve(listener, app).await });
    let settings = Store::default();
    trust(&settings, true);
    World {
        ml: Ml::default(),
        settings,
        port,
        heard,
    }
}

fn trust(settings: &Store, private: bool) {
    let changed = json!({settings::TRUSTED: [".*"], settings::PRIVATE: private.to_string()});
    settings.set_transient(changed.as_object().expect("an object"));
}

fn connector(url: &str, more: &Value) -> Connector {
    let mut body = json!({
        "name": "c", "version": "1", "protocol": "http",
        "credential": {"key": "test-token"},
        "actions": [{"action_type": "predict", "method": "POST", "url": url, "request_body": "{\"a\": 1}",
            "headers": {"Authorization": "Bearer ${credential.key}", "Host": "other.example"}}],
    });
    for (name, value) in more.as_object().into_iter().flatten() {
        body[name.as_str()] = value.clone();
    }
    Connector::read(&body).expect("a connector")
}

impl World {
    async fn call(&self, path: &str, more: Value) -> Result<Vec<Output>, Refusal> {
        let url = format!("http://127.0.0.1:{}{path}", self.port);
        let connector = connector(&url, &more);
        let input = Input::Parameters(std::collections::BTreeMap::new());
        self.ml
            .call(&self.settings, &connector, &input, &|| Ok(()))
            .await
    }

    fn heard(&self) -> Vec<(String, HeaderMap, String)> {
        self.heard.lock().expect("a lock").clone()
    }
}

fn count(outputs: &[Output]) -> Option<&Value> {
    outputs[0].tensors[0].data_as_map.as_ref()?.get("count")
}

#[rstest]
#[tokio::test]
async fn a_request_has_its_own_host_and_the_credentials(#[future(awt)] world: World) {
    world.call("/a?b=c", json!({})).await.expect("an answer");
    let heard = world.heard();
    let (path, headers, body) = &heard[0];
    assert_eq!((path.as_str(), body.as_str()), ("/a?b=c", "{\"a\": 1}"));
    assert_eq!(headers["host"], format!("127.0.0.1:{}", world.port));
    assert_eq!(headers["authorization"], "Bearer test-token");
    assert_eq!(headers["content-type"], "application/json");
}

#[rstest]
#[case::busy("/busy", 3, Some(3))]
#[case::throttled_by_aws("/throttled", 3, Some(2))]
#[case::too_few_tries("/busy", 1, None)]
#[case::no_retries("/busy", 0, None)]
#[case::as_often_as_it_takes("/busy", -1, Some(3))]
#[tokio::test]
async fn a_busy_server_is_asked_again(
    #[future(awt)] world: World,
    #[case] path: &str,
    #[case] retries: i64,
    #[case] answered: Option<u64>,
) {
    let config = json!({"max_retry_times": retries, "retry_backoff_millis": 1});
    let answer = world.call(path, json!({"client_config": config})).await;
    match (answer, answered) {
        (Ok(outputs), Some(times)) => assert_eq!(count(&outputs), Some(&json!(times))),
        (Err(refusal), None) => {
            assert_eq!(refusal.status, 429);
            let tried = usize::try_from(retries).expect("a number") + 1;
            assert_eq!(world.heard().len(), tried);
        }
        (answer, _) => panic!("{answer:?}"),
    }
}

#[rstest]
#[tokio::test]
async fn retries_end_with_their_time(#[future(awt)] world: World) {
    let config =
        json!({"max_retry_times": -1, "retry_backoff_millis": 5000, "retry_timeout_seconds": 1});
    let answer = world.call("/busy", json!({"client_config": config})).await;
    assert_eq!(answer.expect_err("it is busy").status, 429);
    assert_eq!(world.heard().len(), 1);
}

#[rstest]
#[tokio::test]
async fn a_slow_server_is_given_up(#[future(awt)] world: World) {
    let more = json!({"client_config": {"read_timeout": 1}});
    let refusal = world.call("/slow", more).await.expect_err("too slow");
    assert_eq!(
        (refusal.status, refusal.reason.as_str()),
        (
            500,
            "Error communicating with remote model: no answer within 1 seconds"
        )
    );
}

#[rstest]
#[tokio::test]
async fn a_redirect_is_not_followed(#[future(awt)] world: World) {
    let refusal = world.call("/moved", json!({})).await.expect_err("moved");
    assert_eq!(refusal.status, 302);
    assert_eq!(world.heard().len(), 1);
}

#[rstest]
#[tokio::test]
async fn a_private_address_needs_the_setting(#[future(awt)] world: World) {
    trust(&world.settings, false);
    let refusal = world.call("/", json!({})).await.expect_err("private");
    assert_eq!(
        (refusal.status, refusal.reason.as_str()),
        (
            400,
            "Remote inference host name has private ip address: 127.0.0.1"
        )
    );
    assert!(world.heard().is_empty());
}

#[rstest]
#[tokio::test]
async fn calls_can_be_turned_off(#[future(awt)] world: World) {
    let changed = json!({settings::REMOTE: "false"});
    world
        .settings
        .set_transient(changed.as_object().expect("an object"));
    let refusal = world.call("/", json!({})).await.expect_err("off");
    assert_eq!(
        (refusal.status, refusal.kind),
        (500, "illegal_state_exception")
    );
    assert!(world.heard().is_empty());
}

#[rstest]
#[tokio::test]
async fn a_url_that_a_call_completes_is_checked(#[future(awt)] world: World) {
    let start = format!("http://127.0.0.1:{}/a", world.port);
    let changed = json!({settings::TRUSTED: [format!("{start}.*")], settings::PRIVATE: "true"});
    world
        .settings
        .set_transient(changed.as_object().expect("an object"));
    assert!(
        world
            .call("/${parameters.x}", json!({"parameters": {"x": "a"}}))
            .await
            .is_ok()
    );
    let other = world.call("/${parameters.x}", json!({"parameters": {"x": "b"}}));
    let refusal = other.await.expect_err("not trusted");
    assert!(refusal.reason.contains("trusted connector endpoint regex"));
    assert_eq!(world.heard().len(), 1);
}

#[rstest]
#[tokio::test]
async fn a_request_to_aws_is_signed(#[future(awt)] world: World) {
    let more = json!({
        "protocol": "aws_sigv4",
        "credential": {"access_key": "AKIDEXAMPLE", "secret_key": "changeme", "session_token": "test-token", "key": "x"},
        "parameters": {"region": "eu-north-1", "service_name": "bedrock"},
    });
    world
        .call("/model/a%3A0/invoke?b=c%20d", more)
        .await
        .expect("an answer");
    let (_, headers, body) = &world.heard()[0];
    let authorization = headers["authorization"].to_str().expect("text");
    let date = headers["x-amz-date"].to_str().expect("text");
    let hash = headers["x-amz-content-sha256"].to_str().expect("text");
    assert_eq!(hash, sha256_hex(body.as_bytes()));
    assert_eq!(headers["x-amz-security-token"], "test-token");
    // What AWS computes from what it gets.
    let host = format!("127.0.0.1:{}", world.port);
    let signed: Vec<(String, String)> = [
        ("host", host.as_str()),
        ("x-amz-content-sha256", hash),
        ("x-amz-date", date),
        ("x-amz-security-token", "test-token"),
    ]
    .map(|(name, value)| (name.to_owned(), value.to_owned()))
    .to_vec();
    let expected = authorization_for(
        "bedrock",
        &Credentials {
            access_key: "AKIDEXAMPLE".to_owned(),
            secret_key: "changeme".to_owned(),
            session_token: Some("test-token".to_owned()),
        },
        &Signed {
            method: "POST",
            path: "/model/a%253A0/invoke",
            query: &[("b".to_owned(), "c d".to_owned())],
            headers: &signed,
            payload_hash: hash,
            amz_date: date,
            region: "eu-north-1",
        },
    );
    assert_eq!(authorization, expected);
}

#[rstest]
#[case::trusted(true)]
#[case::unknown(false)]
#[tokio::test]
async fn a_server_with_tls_needs_a_known_authority(#[case] known: bool) {
    let dir = tempfile::tempdir().expect("a directory");
    let certified = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).expect("cert");
    let (cert, key) = (dir.path().join("cert.pem"), dir.path().join("key.pem"));
    std::fs::write(&cert, certified.cert.pem()).expect("written");
    std::fs::write(&key, certified.signing_key.serialize_pem()).expect("written");
    let acceptor = crate::tls::acceptor(&cert, &key).expect("an acceptor");
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("an address").port();
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.expect("a connection");
        if let Ok(stream) = acceptor.accept(stream).await {
            let service = hyper::service::service_fn(|_| async {
                let body = http_body_util::Full::new(Bytes::from_static(b"{\"count\": 7}"));
                Ok::<_, std::convert::Infallible>(axum::http::Response::new(body))
            });
            let served = hyper::server::conn::http1::Builder::new()
                .serve_connection(hyper_util::rt::TokioIo::new(stream), service);
            drop(served.await);
        }
    });
    let ml = Ml::new(&config::ml::Ml {
        ca_file: known.then_some(cert),
        host_deny_list: Vec::new(),
        ..config::ml::Ml::default()
    })
    .expect("a connector");
    let settings = Store::default();
    trust(&settings, true);
    let connector = connector(&format!("https://localhost:{port}/"), &json!({}));
    let input = Input::Parameters(std::collections::BTreeMap::new());
    let answer = ml.call(&settings, &connector, &input, &|| Ok(())).await;
    if known {
        assert_eq!(count(&answer.expect("an answer")), Some(&json!(7)));
    } else {
        let refusal = answer.expect_err("an unknown authority");
        assert!(refusal.reason.contains("certificate"), "{}", refusal.reason);
    }
}

#[rstest]
#[case::no_url("words", "create uri from endpoint")]
#[case::another_scheme("ftp://a.example/", "create uri from endpoint")]
#[case::no_host("http://", "create uri from endpoint")]
#[case::a_user("http://a:b@c.example/", "must not contain user information")]
fn an_address_that_cannot_be_called_is_refused(#[case] url: &str, #[case] reason: &str) {
    let refusal = address(url).expect_err("it cannot be called");
    assert_eq!(refusal.status, 400);
    assert!(refusal.reason.contains(reason), "{}", refusal.reason);
}

#[rstest]
#[case::a_name("a b", "test-token")]
#[case::a_value("a", "test\ntoken")]
fn a_header_that_cannot_be_sent_keeps_its_value_secret(#[case] name: &str, #[case] value: &str) {
    let refusal = headers(&[(name.to_owned(), value.to_owned())]).expect_err("no header");
    let reason = format!("The header '{name}' cannot be sent");
    assert_eq!((refusal.status, refusal.reason), (400, reason));
}
