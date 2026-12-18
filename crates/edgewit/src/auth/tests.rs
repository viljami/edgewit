//! Token auth: loading the token, checking a header, the 401 and the exposure warning (spec §6, ADR 0010).

use std::{fs, path::PathBuf};

use axum::{
    Router,
    http::{HeaderValue, StatusCode, header},
    routing::get,
};
use axum_test::TestServer;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use rstest::rstest;

use super::{Guard, cleartext_warning, exposure_warning, protect, transport_warning};
use crate::config::Auth;

const TOKEN: &str = "test-token";

fn enabled(token_file: Option<PathBuf>) -> Auth {
    Auth {
        enabled: true,
        token_file,
        ..Auth::default()
    }
}

fn guard() -> Guard {
    Guard::load(&enabled(None), Some(TOKEN.to_owned()))
        .expect("load")
        .expect("enabled")
}

fn basic(credentials: &str) -> String {
    format!("Basic {}", STANDARD.encode(credentials))
}

#[test]
fn disabled_auth_has_no_guard_even_with_a_token() {
    let guard = Guard::load(&Auth::default(), Some(TOKEN.to_owned())).expect("load");

    assert!(guard.is_none());
}

#[test]
fn the_token_file_is_read_and_its_final_newline_dropped() {
    let dir = tempfile::tempdir().expect("temp dir");
    let file = dir.path().join("token");
    fs::write(&file, format!("{TOKEN}\n")).expect("write token");

    let guard = Guard::load(&enabled(Some(file)), None)
        .expect("load")
        .expect("enabled");

    assert!(guard.allows(Some(&HeaderValue::from_static("Bearer test-token"))));
}

#[rstest]
#[case::no_token(None, None, "there is no token")]
#[case::both(Some("/run/secrets/token"), Some(TOKEN), "both set")]
#[case::empty_env(None, Some(" \n"), "empty")]
#[case::unreadable_file(Some("/nonexistent/token"), None, "/nonexistent/token")]
fn an_unusable_token_fails_fast(
    #[case] file: Option<&str>,
    #[case] env: Option<&str>,
    #[case] message: &str,
) {
    let err = Guard::load(&enabled(file.map(PathBuf::from)), env.map(str::to_owned))
        .expect_err("refused");

    assert!(err.contains(message), "{err}");
}

#[test]
fn debug_never_shows_the_token() {
    let shown = format!("{:?}", guard());

    assert!(!shown.contains(TOKEN), "{shown}");
}

#[rstest]
#[case::bearer("Bearer test-token", true)]
#[case::bearer_any_case("bearer test-token", true)]
#[case::basic(&basic("edgewit:test-token"), true)]
#[case::basic_password_with_colon(&basic("edgewit:test-token:x"), false)]
#[case::bearer_wrong_token("Bearer test-tokem", false)]
#[case::bearer_prefix_of_token("Bearer test", false)]
#[case::bearer_longer_token("Bearer test-token2", false)]
#[case::bearer_empty("Bearer ", false)]
#[case::basic_wrong_user(&basic("admin:test-token"), false)]
#[case::basic_wrong_password(&basic("edgewit:changeme"), false)]
#[case::basic_no_colon(&basic("edgewit"), false)]
#[case::basic_not_base64("Basic !!!", false)]
#[case::other_scheme("Token test-token", false)]
#[case::bare_token("test-token", false)]
fn the_header_must_carry_the_token(#[case] authorization: &str, #[case] allowed: bool) {
    let value = HeaderValue::from_str(authorization).expect("header value");

    assert_eq!(guard().allows(Some(&value)), allowed, "{authorization}");
}

#[test]
fn a_missing_header_is_refused() {
    assert!(!guard().allows(None));
}

#[test]
fn the_basic_user_name_is_configurable() {
    let auth = Auth {
        basic_username: "fluentbit".to_owned(),
        ..enabled(None)
    };
    let guard = Guard::load(&auth, Some(TOKEN.to_owned()))
        .expect("load")
        .expect("enabled");

    let value = HeaderValue::from_str(&basic("fluentbit:test-token")).expect("header value");
    assert!(guard.allows(Some(&value)));
}

fn protected_server() -> TestServer {
    let router = Router::new()
        .route("/", get(|| async { "root" }))
        .route("/_cluster/health", get(|| async { "health" }))
        .route(
            "/logs",
            get(|| async { "logs" }).put(|| async { "created" }),
        );
    TestServer::new(protect(router, guard()))
}

#[rstest]
#[case::root("/")]
#[case::health("/_cluster/health")]
#[tokio::test]
async fn root_and_health_need_no_token(#[case] path: &str) {
    let response = protected_server().get(path).await;

    assert_eq!(response.status_code(), StatusCode::OK);
}

#[rstest]
#[case::get_index("GET", "/logs")]
#[case::put_index("PUT", "/logs")]
#[case::head_root("HEAD", "/")]
#[case::unknown_path("GET", "/_nothing")]
#[tokio::test]
async fn other_requests_without_a_token_get_401_and_a_challenge(
    #[case] method: &str,
    #[case] path: &str,
) {
    let method = method.parse().expect("method");

    let response = protected_server().method(method, path).await;

    assert_eq!(response.status_code(), StatusCode::UNAUTHORIZED);
    let challenges: Vec<_> = response
        .headers()
        .get_all(header::WWW_AUTHENTICATE)
        .iter()
        .map(|value| value.to_str().expect("ascii"))
        .collect();
    assert_eq!(
        challenges,
        [r#"Basic realm="Edgewit""#, r#"Bearer realm="Edgewit""#]
    );
}

#[tokio::test]
async fn a_request_with_the_token_reaches_the_handler() {
    let response = protected_server()
        .put("/logs")
        .add_header(header::AUTHORIZATION, "Bearer test-token")
        .await;

    assert_eq!(response.status_code(), StatusCode::OK);
    assert_eq!(response.text(), "created");
}

#[rstest]
#[case::any_address_without_auth(false, "0.0.0.0:9200", true)]
#[case::lan_address_without_auth(false, "192.168.1.5:9200", true)]
#[case::loopback_without_auth(false, "127.0.0.1:9200", false)]
#[case::ipv6_loopback_without_auth(false, "[::1]:9200", false)]
#[case::any_address_with_auth(true, "0.0.0.0:9200", false)]
fn auth_off_on_a_reachable_address_warns(
    #[case] auth_enabled: bool,
    #[case] bind: &str,
    #[case] warns: bool,
) {
    let auth = Auth {
        enabled: auth_enabled,
        ..Auth::default()
    };

    let warning = exposure_warning(&auth, bind.parse().expect("socket address"));

    assert_eq!(warning.is_some(), warns, "{warning:?}");
}

#[rstest]
#[case::auth_on_reachable(true, "0.0.0.0:9200", true)]
#[case::auth_on_loopback(true, "127.0.0.1:9200", false)]
#[case::auth_off(false, "0.0.0.0:9200", false)]
fn a_token_over_cleartext_on_a_reachable_address_warns(
    #[case] auth_enabled: bool,
    #[case] bind: &str,
    #[case] warns: bool,
) {
    let auth = Auth {
        enabled: auth_enabled,
        ..Auth::default()
    };

    let warning = cleartext_warning(&auth, bind.parse().expect("socket address"));

    assert_eq!(warning.is_some(), warns, "{warning:?}");
}

#[rstest]
#[case::open_reachable(false, "0.0.0.0:9300", false, true)]
#[case::token_reachable(true, "0.0.0.0:9300", false, true)]
#[case::mutual_tls(false, "0.0.0.0:9300", true, false)]
#[case::loopback(false, "127.0.0.1:9300", false, false)]
fn a_transport_without_mutual_tls_on_a_reachable_address_warns(
    #[case] auth_enabled: bool,
    #[case] transport: &str,
    #[case] mutual_tls: bool,
    #[case] warns: bool,
) {
    let auth = Auth {
        enabled: auth_enabled,
        ..Auth::default()
    };

    let warning = transport_warning(
        &auth,
        transport.parse().expect("socket address"),
        mutual_tls,
    );

    assert_eq!(warning.is_some(), warns, "{warning:?}");
}

/// [`protected_server`] where each request comes from the address in its `x-peer` header, as the accept loop puts
/// the client's address on every request.
fn protected_server_with_peers() -> TestServer {
    let router = Router::new().route("/logs", get(|| async { "logs" }));
    let app = protect(router, guard()).layer(axum::middleware::map_request(
        |mut request: axum::extract::Request| async move {
            let peer: std::net::SocketAddr = request
                .headers()
                .get("x-peer")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse().ok())
                .expect("an x-peer header");
            request
                .extensions_mut()
                .insert(axum::extract::ConnectInfo(peer));
            request
        },
    ));
    TestServer::new(app)
}

#[tokio::test]
async fn a_client_with_too_many_wrong_tokens_is_blocked_even_with_the_right_one() {
    let server = protected_server_with_peers();
    let call = |peer: &'static str, token: &'static str| {
        server
            .get("/logs")
            .add_header("x-peer", peer)
            .add_header(header::AUTHORIZATION, format!("Bearer {token}"))
    };
    for _ in 0..edgewit_security::lockout::ALLOWED_TRIES {
        assert_eq!(
            call("192.0.2.1:1000", "wrong").await.status_code(),
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        call("192.0.2.1:1001", TOKEN).await.status_code(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call("192.0.2.2:1000", TOKEN).await.status_code(),
        StatusCode::OK
    );
}

#[tokio::test]
async fn requests_without_credentials_never_block_a_client() {
    let server = protected_server_with_peers();
    for _ in 0..=edgewit_security::lockout::ALLOWED_TRIES {
        let response = server
            .get("/logs")
            .add_header("x-peer", "192.0.2.1:1000")
            .await;
        assert_eq!(response.status_code(), StatusCode::UNAUTHORIZED);
    }
    let response = server
        .get("/logs")
        .add_header("x-peer", "192.0.2.1:1000")
        .add_header(header::AUTHORIZATION, "Bearer test-token")
        .await;
    assert_eq!(response.status_code(), StatusCode::OK);
}

#[rstest]
#[case::short(
    TOKEN,
    Some(
        "the auth token has 10 bytes; use at least 32 random ones, for example from `openssl rand -hex 32`"
    )
)]
#[case::exactly_32(&"a".repeat(32), None)]
fn a_short_token_draws_a_warning(#[case] token: &str, #[case] expected: Option<&str>) {
    let guard = Guard::load(&enabled(None), Some(token.to_owned()))
        .expect("load")
        .expect("enabled");
    assert_eq!(guard.weak_token_warning().as_deref(), expected);
}
