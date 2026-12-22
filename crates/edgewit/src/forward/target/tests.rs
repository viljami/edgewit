//! Requests to a target, against a listener that shows what it got.

use axum::{Router, http::HeaderMap, routing::any};
use rstest::rstest;
use serde_json::json;

use super::Targets;
use crate::{
    config::{
        audit::Secret,
        forward::{Forward, Target},
    },
    forward::bulk::{Batch, Verdict},
};

/// The targets of a node whose one target, `central`, is `url`.
fn targets(
    url: String,
    password: Option<&str>,
    password_file: Option<&std::path::Path>,
) -> Targets {
    let target = Target {
        url,
        username: Some("edge".to_owned()),
        password: password.map(|password| Secret(password.to_owned())),
        password_file: password_file.map(Into::into),
        ca_file: None,
    };
    let config = Forward {
        targets: [("central".to_owned(), target)].into(),
    };
    Targets::new(&config).expect("targets")
}

/// A server that takes one operation from `edge` with the password `changeme`, and its URL.
async fn central() -> String {
    let answer = |headers: HeaderMap| async move {
        let authorization = headers
            .get("authorization")
            .and_then(|value| value.to_str().ok());
        let known = authorization == Some("Basic ZWRnZTpjaGFuZ2VtZQ==");
        let status = if known { 200 } else { 401 };
        let status = axum::http::StatusCode::from_u16(status).expect("a status");
        let body = json!({"items": [{"index": {"_id": "a", "status": 201}}]});
        (status, body.to_string())
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("an address"));
    let app = Router::new().route("/_bulk", any(answer));
    tokio::spawn(async move { axum::serve(listener, app).await });
    url
}

fn batch() -> Batch {
    Batch {
        body: "{}\n{}\n".to_owned(),
        operations: 1,
    }
}

#[rstest]
#[tokio::test]
async fn a_password_comes_from_the_configuration_or_a_file(#[values(true, false)] file: bool) {
    let dir = tempfile::tempdir().expect("a directory");
    let path = dir.path().join("password");
    std::fs::write(&path, "changeme\n").expect("write");
    let password = (!file).then_some("changeme");
    let targets = targets(central().await, password, file.then_some(path.as_path()));
    let target = targets.get("central").expect("the target");
    let taken = Verdict::Taken {
        refused: 0,
        first: None,
    };
    assert_eq!(target.send(batch()).await, taken);
    assert!(!format!("{targets:?}").contains("changeme"));

    // A changed file is read for the next request.
    std::fs::write(&path, "other").expect("write");
    let again = target.send(batch()).await;
    let Verdict::Later(failure) = again else {
        assert!(!file, "{again:?}");
        return;
    };
    assert_eq!(failure.reason, "the target answered HTTP 401");
}

#[tokio::test]
async fn an_unreachable_target_is_tried_again() {
    let free = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}", free.local_addr().expect("an address"));
    drop(free);
    let targets = targets(url, Some("changeme"), None);
    let sent = targets
        .get("central")
        .expect("the target")
        .send(batch())
        .await;
    let Verdict::Later(failure) = sent else {
        panic!("{sent:?}");
    };
    assert_eq!(failure.kind, "connect_exception");
    assert!(!failure.reason.contains("changeme"), "{failure:?}");
}
