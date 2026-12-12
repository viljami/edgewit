//! Token auth on the released image (spec §6): Bearer and Basic, the open endpoints, the 401 and the startup checks.
//!
//! Each test starts its own container from `EDGEWIT_IMAGE`. The token is the obviously fake `test-token`.

use std::{
    fs::{self, Permissions},
    os::unix::fs::PermissionsExt,
};

use reqwest::{Client, Method, StatusCode, header};
use rstest::rstest;

use crate::container::Container;

const TOKEN_ENV: &str = "EDGEWIT_AUTH_TOKEN=test-token";
const ENABLED_ENV: &str = "EDGEWIT_AUTH__ENABLED=true";

/// A container with auth enabled by `docker_args`, and its base URL once `GET /` answers.
async fn start(docker_args: &[&str]) -> (Container, String) {
    let args: Vec<&str> = [docker_args, &["-p", "127.0.0.1::9200"]].concat();
    let container = Container::start(&args, &[]).await;
    assert_eq!(container.wait_for_root(9200).await, 200);
    let base = format!("http://127.0.0.1:{}", container.host_port(9200).await);
    (container, base)
}

async fn status(base: &str, method: Method, path: &str, authorization: Option<&str>) -> StatusCode {
    let mut request = Client::new().request(method, format!("{base}{path}"));
    if let Some(authorization) = authorization {
        request = request.header(header::AUTHORIZATION, authorization);
    }
    request.send().await.expect("request").status()
}

#[tokio::test]
async fn auth_guards_every_endpoint_but_root_and_health() {
    let (_container, base) = start(&["-e", ENABLED_ENV, "-e", TOKEN_ENV]).await;

    for path in ["/", "/_cluster/health"] {
        assert_eq!(
            status(&base, Method::GET, path, None).await,
            StatusCode::OK,
            "{path}"
        );
    }
    for (method, path) in [
        (Method::GET, "/_cat/indices"),
        (Method::PUT, "/logs"),
        (Method::HEAD, "/"),
        (Method::GET, "/_edgewit/openapi.json"),
        (Method::GET, "/_edgewit/docs"),
    ] {
        assert_eq!(
            status(&base, method.clone(), path, None).await,
            StatusCode::UNAUTHORIZED,
            "{method} {path}"
        );
    }
}

#[tokio::test]
async fn a_missing_or_wrong_token_gets_401_with_a_challenge() {
    let (_container, base) = start(&["-e", ENABLED_ENV, "-e", TOKEN_ENV]).await;

    for authorization in [None, Some("Bearer changeme")] {
        let mut request = Client::new().get(format!("{base}/_cat/indices"));
        if let Some(authorization) = authorization {
            request = request.header(header::AUTHORIZATION, authorization);
        }
        let response = request.send().await.expect("request");

        assert_eq!(
            response.status(),
            StatusCode::UNAUTHORIZED,
            "{authorization:?}"
        );
        let challenges: Vec<_> = response
            .headers()
            .get_all(header::WWW_AUTHENTICATE)
            .iter()
            .map(|value| value.to_str().expect("ascii").to_owned())
            .collect();
        assert!(
            challenges
                .iter()
                .any(|challenge| challenge.starts_with("Basic ")),
            "{challenges:?}"
        );
        assert_eq!(response.text().await.expect("body"), "Unauthorized");
    }
}

#[tokio::test]
async fn bearer_and_basic_with_the_token_are_accepted() {
    let (_container, base) = start(&["-e", ENABLED_ENV, "-e", TOKEN_ENV]).await;
    let client = Client::new();

    let bearer = client
        .put(format!("{base}/logs"))
        .bearer_auth("test-token")
        .send()
        .await
        .expect("request");
    let basic = client
        .get(format!("{base}/logs"))
        .basic_auth("edgewit", Some("test-token"))
        .send()
        .await
        .expect("request");
    let wrong_user = client
        .get(format!("{base}/logs"))
        .basic_auth("admin", Some("test-token"))
        .send()
        .await
        .expect("request");

    assert_eq!(bearer.status(), StatusCode::OK);
    assert_eq!(basic.status(), StatusCode::OK);
    assert_eq!(wrong_user.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn the_token_can_come_from_a_file() {
    let dir = tempfile::tempdir().expect("temp dir");
    let file = dir.path().join("token");
    fs::write(&file, "test-token\n").expect("write token");
    fs::set_permissions(dir.path(), Permissions::from_mode(0o755)).expect("chmod dir");
    fs::set_permissions(&file, Permissions::from_mode(0o644)).expect("chmod file");
    let mount = format!("{}:/secrets:ro", dir.path().display());

    let (_container, base) = start(&[
        "-v",
        &mount,
        "-e",
        ENABLED_ENV,
        "-e",
        "EDGEWIT_AUTH__TOKEN_FILE=/secrets/token",
    ])
    .await;

    let path = "/_cat/indices";
    assert_eq!(
        status(&base, Method::GET, path, Some("Bearer test-token")).await,
        StatusCode::OK
    );
    assert_eq!(
        status(&base, Method::GET, path, None).await,
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn auth_enabled_without_a_token_stops_at_startup() {
    let container = Container::start(&["-e", ENABLED_ENV], &[]).await;

    let code = container.docker("wait", &[]).await;

    assert_eq!(code.trim(), "1");
    let logs = container.logs().await;
    assert!(logs.contains("EDGEWIT_AUTH_TOKEN"), "{logs}");
}

#[rstest]
#[case::disabled_on_any_address(&[], true)]
#[case::enabled(&["-e", ENABLED_ENV, "-e", TOKEN_ENV], false)]
#[tokio::test]
async fn auth_off_on_a_reachable_address_logs_a_warning(
    #[case] docker_args: &[&str],
    #[case] warns: bool,
) {
    let (container, _base) = start(docker_args).await;

    let logs = container.logs().await;
    let warned = logs
        .lines()
        .any(|line| line.contains("WARN") && line.contains("auth is disabled"));
    assert_eq!(warned, warns, "{logs}");
    assert!(
        !logs.contains("test-token"),
        "the token is in the logs:\n{logs}"
    );
}
