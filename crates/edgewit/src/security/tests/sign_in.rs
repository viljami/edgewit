//! Signing in through the domains of `config.yml`: which one takes a request, and what a refusal asks for. The expected
//! answers are those of OpenSearch 3.10.1 with the same file.

use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum_test::{TestRequest, TestResponse};
use base64::{
    Engine as _,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use edgewit_security::{audit::AuditConfig, lockout::ALLOWED_TRIES};
use ring::hmac;
use rstest::rstest;
use serde_json::{Value, json};

use super::{
    as_login, as_user,
    fixture::{Fixture, PEER, file, fixture_with},
    indices,
};

/// Obviously no secret, and long enough for HS256.
const SECRET: &[u8] = b"changeme-changeme-changeme-changeme";

/// The server with `domains` as `authc`.
fn server(domains: &str) -> Fixture {
    server_with("{}", domains)
}

/// The server with `http` as `http` and `domains` as `authc`.
fn server_with(http: &str, domains: &str) -> Fixture {
    let text = format!("config: {{dynamic: {{http: {http}, authc: {{{domains}}}}}}}")
        .replace("KEY", &STANDARD.encode(SECRET));
    fixture_with(
        &[("config.yml", file("config", &text))],
        |_: AuditConfig| None,
    )
}

const TOKENS: &str = "tokens: {order: 0, http_authenticator: {type: jwt, challenge: false, config: {signing_key: KEY, \
                      roles_key: roles, jwt_url_parameter: token}}, authentication_backend: {type: noop}}";
const ASKS: &str = "asks: {order: 0, http_authenticator: {type: jwt, challenge: true, config: {signing_key: KEY, \
                    jwt_header: X-Token}}, authentication_backend: {type: noop}}";
const BASIC: &str = "basic: {order: 1, http_authenticator: {type: basic, challenge: true}}";
const SILENT: &str = "basic: {order: 1, http_authenticator: {type: basic, challenge: false}}";

/// A token with `claims`, signed with `secret`.
fn token(claims: &Value, secret: &[u8]) -> String {
    let part = |value: &Value| URL_SAFE_NO_PAD.encode(value.to_string());
    let signed = format!("{}.{}", part(&json!({"alg": "HS256"})), part(claims));
    let signature = hmac::sign(
        &hmac::Key::new(hmac::HMAC_SHA256, secret),
        signed.as_bytes(),
    );
    format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature))
}

fn with_token(request: TestRequest, token: &str) -> TestRequest {
    request.add_header(header::AUTHORIZATION, format!("Bearer {token}"))
}

fn asked(response: &TestResponse) -> (StatusCode, Option<String>, String) {
    let challenge = response
        .maybe_header(header::WWW_AUTHENTICATE)
        .map(|value| value.to_str().expect("text").to_owned());
    (response.status_code(), challenge, response.text())
}

#[tokio::test]
async fn a_token_signs_in_with_the_roles_its_claims_map_to() {
    let fixture = server(&format!("{TOKENS}, {BASIC}"));
    let server = &fixture.server;
    indices(server).await;
    let reader = token(&json!({"sub": "reader", "dept": "ops"}), SECRET);
    let admin = token(&json!({"sub": "ann", "roles": ["admin"]}), SECRET);

    let info = with_token(server.get("/_plugins/_security/authinfo"), &reader).await;
    let info: Value = info.json();
    assert_eq!(info["user_name"], "reader");
    assert_eq!(info["roles"], json!(["logs_reader"]));
    assert_eq!(
        info["custom_attribute_names"],
        json!(["attr.jwt.dept", "attr.jwt.sub"])
    );

    let allowed = with_token(server.get("/logs-a/_search"), &reader).await;
    allowed.assert_status_ok();
    let refused = with_token(server.get("/secret/_search"), &reader).await;
    refused.assert_status(StatusCode::FORBIDDEN);
    let all = with_token(server.get("/secret/_search"), &admin).await;
    all.assert_status_ok();
    let forged = token(&json!({"sub": "admin", "roles": "admin"}), &[b'x'; 32]);
    let forged = with_token(server.get("/logs-a/_search"), &forged).await;
    forged.assert_status(StatusCode::UNAUTHORIZED);
}

/// Edgewit refuses parameters it does not know, so an answer shows that the token was taken out of the URL.
#[tokio::test]
async fn a_token_in_the_url_does_not_reach_the_api() {
    let fixture = server(&format!("{TOKENS}, {BASIC}"));
    let admin = token(&json!({"sub": "ann", "roles": ["admin"]}), SECRET);

    for path in [
        "/_cat/indices?token=TOKEN",
        "/_cat/indices?v=true&token=TOKEN&h=index",
    ] {
        let answer = fixture.server.get(&path.replace("TOKEN", &admin)).await;
        answer.assert_status_ok();
    }
    let unknown = fixture.server.get("/_cat/indices?tokens=1").await;
    unknown.assert_status(StatusCode::UNAUTHORIZED);
}

#[rstest]
#[case::passwords_ask_last(&[TOKENS, BASIC], Some(r#"Basic realm="OpenSearch Security""#), "Unauthorized")]
#[case::tokens_ask_first(&[ASKS, BASIC], Some(r#"Bearer realm="OpenSearch Security""#), "")]
#[case::nobody_asks(&[TOKENS, SILENT], None, "Authentication finally failed")]
#[tokio::test]
async fn a_refusal_asks_for_the_credentials_of_the_domain_that_asks(
    #[case] domains: &[&str],
    #[case] challenge: Option<&str>,
    #[case] body: &str,
) {
    let fixture = server(&domains.join(", "));
    let (name, value) = as_login("admin", "wrong-password");
    let wrong = fixture.server.get("/").add_header(name, value).await;
    let expected = (
        StatusCode::UNAUTHORIZED,
        challenge.map(str::to_owned),
        body.to_owned(),
    );

    assert_eq!(asked(&fixture.server.get("/").await), expected);
    assert_eq!(asked(&wrong), expected);
}

/// A domain that asks for its own credentials ends the search: the next one is not tried.
#[rstest]
#[case::tokens_do_not_ask(&[TOKENS, BASIC], StatusCode::OK)]
#[case::tokens_ask(&[ASKS, BASIC], StatusCode::UNAUTHORIZED)]
#[case::no_passwords(&[TOKENS], StatusCode::UNAUTHORIZED)]
#[tokio::test]
async fn a_password_works_when_a_domain_takes_it(
    #[case] domains: &[&str],
    #[case] expected: StatusCode,
) {
    let fixture = server(&domains.join(", "));
    let (name, value) = as_user("admin");
    let answer = fixture.server.get("/").add_header(name, value).await;
    answer.assert_status(expected);
}

/// The names of API keys are not for the identity provider to give. Later domains are neither tried nor asked for.
#[rstest]
#[case::does_not_ask(TOKENS, None, "Authentication finally failed")]
#[case::asks(ASKS, Some(r#"Bearer realm="OpenSearch Security""#), "")]
#[tokio::test]
async fn a_token_cannot_claim_a_reserved_name(
    #[case] domain: &str,
    #[case] challenge: Option<&str>,
    #[case] body: &str,
) {
    let fixture = server_with(
        "{anonymous_auth_enabled: true}",
        &format!("{domain}, {BASIC}"),
    );
    let claimed = token(&json!({"sub": "token:x", "roles": "admin"}), SECRET);
    let request = with_token(fixture.server.get("/"), &claimed);
    let refused = request.add_header("x-token", claimed).await;
    let expected = (
        StatusCode::UNAUTHORIZED,
        challenge.map(str::to_owned),
        body.to_owned(),
    );
    assert_eq!(asked(&refused), expected);
}

/// The tokens of many users may expire behind the one address of Dashboards.
#[tokio::test]
async fn refused_tokens_do_not_lock_an_address_out() {
    let fixture = server(&format!("{TOKENS}, {BASIC}"));
    let expired = token(&json!({"sub": "reader", "exp": 1}), SECRET);
    let valid = token(&json!({"sub": "admin", "roles": "admin"}), SECRET);
    let from = |token: &str| {
        with_token(fixture.server.get("/"), token).add_header(PEER, "192.0.2.1:40000")
    };

    for _ in 0..=ALLOWED_TRIES {
        from(&expired).await.assert_status(StatusCode::UNAUTHORIZED);
    }
    from(&valid).await.assert_status_ok();
}

const ANONYMOUS: &str = "opendistro_security_anonymous";

/// Who the server takes the request for, or else the status.
fn who(answer: &TestResponse) -> String {
    match answer.status_code() {
        StatusCode::OK => answer.json::<Value>()["user_name"]
            .as_str()
            .expect("a name")
            .to_owned(),
        refused => refused.to_string(),
    }
}

/// Wrong credentials are never anonymous, but a refused token in a header of its own is as good as none.
#[rstest]
#[case::nothing("", None, ANONYMOUS)]
#[case::asked_for("?auth_type=anonymous", None, ANONYMOUS)]
#[case::asked_for_another("?auth_type=basic", None, "401 Unauthorized")]
#[case::right_password("?auth_type=anonymous", Some(as_user("admin")), "admin")]
#[case::wrong_password("", Some(as_login("admin", "wrong")), "401 Unauthorized")]
#[case::wrong_password_asked_for(
    "?auth_type=anonymous",
    Some(as_login("admin", "wrong")),
    "401 Unauthorized"
)]
#[case::wrong_token("", Some((header::AUTHORIZATION, HeaderValue::from_static("Bearer x"))), "401 Unauthorized")]
#[case::wrong_token_asked_for(
    "?auth_type=anonymous",
    Some((header::AUTHORIZATION, HeaderValue::from_static("Bearer x"))),
    ANONYMOUS
)]
#[case::wrong_token_elsewhere("", Some((HeaderName::from_static("x-token"), HeaderValue::from_static("a.b.c"))), ANONYMOUS)]
#[tokio::test]
async fn a_request_without_credentials_is_anonymous_where_allowed(
    #[case] query: &str,
    #[case] credentials: Option<(HeaderName, HeaderValue)>,
    #[case] expected: &str,
) {
    let fixture = server_with(
        "{anonymous_auth_enabled: true}",
        &format!("{ASKS}, {BASIC}"),
    );
    let mut request = fixture
        .server
        .get(&format!("/_plugins/_security/authinfo{query}"));
    if let Some((name, value)) = credentials {
        request = request.add_header(name, value);
    }
    assert_eq!(who(&request.await), expected);
}

#[tokio::test]
async fn anonymous_requests_have_the_roles_of_their_backend_role() {
    let mapping = format!(
        "all_access: {{backend_roles: [admin]}}\nlogs_reader: {{backend_roles: [{ANONYMOUS}_backendrole]}}\n"
    );
    let config = format!(
        "config: {{dynamic: {{http: {{anonymous_auth_enabled: true}}, authc: {{{BASIC}}}}}}}"
    );
    let fixture = fixture_with(
        &[
            ("config.yml", file("config", &config)),
            ("roles_mapping.yml", file("rolesmapping", &mapping)),
        ],
        |_: AuditConfig| None,
    );
    let server = &fixture.server;
    indices(server).await;

    let allowed = server.get("/logs-a/_search?auth_type=anonymous").await;
    allowed.assert_status_ok();
    let refused = server.get("/secret/_search").await;
    refused.assert_status(StatusCode::FORBIDDEN);
    let reason = &refused.json::<Value>()["error"]["reason"];
    assert_eq!(
        reason,
        "no permissions for [indices:data/read/search] and User [name=opendistro_security_anonymous, \
         backend_roles=[opendistro_security_anonymous_backendrole], requestedTenant=null]"
    );
}

/// The parameter means something only where anonymous requests are allowed.
#[tokio::test]
async fn without_anonymous_requests_their_parameter_is_unknown() {
    let fixture = server(BASIC);
    let path = "/_search?auth_type=anonymous";
    let (name, value) = as_user("admin");
    let known = fixture.server.get(path).add_header(name, value).await;
    known.assert_status(StatusCode::BAD_REQUEST);
    let nobody = fixture.server.get(path).await;
    nobody.assert_status(StatusCode::UNAUTHORIZED);
}
