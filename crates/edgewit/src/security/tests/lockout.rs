//! Failed logins are counted per client address, and a client that fails too often is refused, whatever it sends.

use axum::http::StatusCode;
use edgewit_security::lockout::ALLOWED_TRIES;

use super::{PASSWORD, as_login, as_user, fixture, fixture::PEER};

const GUESSER: &str = "192.0.2.1:40000";

async fn login(server: &axum_test::TestServer, password: &str, peer: &str) -> StatusCode {
    let (name, value) = as_login("admin", password);
    server
        .get("/")
        .add_header(name, value)
        .add_header(PEER, peer)
        .await
        .status_code()
}

#[tokio::test]
async fn a_client_that_guesses_too_often_is_refused_even_with_the_right_password() {
    let fixture = fixture();
    let server = &fixture.server;

    for _ in 1..ALLOWED_TRIES {
        login(server, "wrong-password", GUESSER).await;
    }
    let before = login(server, PASSWORD, GUESSER).await;
    login(server, "wrong-password", GUESSER).await;
    let blocked = login(server, PASSWORD, GUESSER).await;
    let other_port = login(server, PASSWORD, "192.0.2.1:50000").await;
    let other_client = login(server, PASSWORD, "192.0.2.2:40000").await;

    assert_eq!(before, StatusCode::OK);
    assert_eq!(blocked, StatusCode::UNAUTHORIZED);
    assert_eq!(other_port, StatusCode::UNAUTHORIZED);
    assert_eq!(other_client, StatusCode::OK);
}

/// As a load balancer's probe does, which must not lock out the clients behind the same address.
#[tokio::test]
async fn requests_without_credentials_are_not_counted_as_guesses() {
    let fixture = fixture();
    let server = &fixture.server;

    for _ in 0..=ALLOWED_TRIES {
        let anonymous = server.get("/").add_header(PEER, GUESSER).await;
        anonymous.assert_status(StatusCode::UNAUTHORIZED);
    }

    let (name, value) = as_user("admin");
    let known = server
        .get("/")
        .add_header(name, value)
        .add_header(PEER, GUESSER)
        .await;
    known.assert_status_ok();
}
