//! Signing in with a directory that runs in the test. What OpenSearch makes of a real one is in ADR 0192.

mod fake;

use std::path::Path;

use axum::http::StatusCode;
use edgewit_security::{audit::AuditConfig, authc, lockout::ALLOWED_TRIES};
use rstest::rstest;
use serde_json::{Value, json};

use self::fake::{Fake, READER};
use super::*;
use crate::security::tests::{
    PASSWORD, as_login,
    fixture::{Fixture, PEER, fixture_with},
};

/// The settings for the directory at `port`, and `more` of them.
fn settings(host: &str, more: &Value) -> Value {
    let mut settings = json!({
        "hosts": [host],
        "bind_dn": READER.0,
        "password": READER.1,
        "userbase": "ou=people",
        "usersearch": "(uid={0})",
        "username_attribute": "uid",
        "rolebase": "ou=groups",
        "rolename": "cn",
    });
    for (name, value) in more.as_object().expect("settings") {
        settings[name] = value.clone();
    }
    settings
}

/// Directories of a domain `users`, and of `roles` that come from `groups`.
fn directories(dir: &Path, users: &Value, groups: Option<&Value>) -> Result<Directories, String> {
    let of = |config: &Value| json!({"type": "ldap", "config": config});
    let mut dynamic = json!({"authc": {"users": {
        "http_authenticator": {"type": "basic"},
        "authentication_backend": of(users),
    }}});
    if let Some(groups) = groups {
        dynamic["authz"] = json!({"groups": {"authorization_backend": of(groups)}});
    }
    let text = json!({
        "_meta": {"type": "config", "config_version": 2},
        "config": {"dynamic": dynamic},
    });
    let authc = authc::parse(&text.to_string(), dir, &|_| None).expect("the domains");
    Directories::new(&authc)
}

fn there(users: &Value, groups: Option<&Value>) -> Directories {
    directories(Path::new(""), users, groups).expect("directories")
}

fn user(name: &str) -> User {
    User {
        name: name.to_owned(),
        backend_roles: vec!["own".to_owned()],
        attributes: std::collections::BTreeMap::new(),
        security_roles: Vec::new(),
    }
}

#[rstest]
#[case::right("ann", "changeme-ann", json!({}), Some("ann"))]
#[case::wrong("ann", "changeme-bob", json!({}), None)]
#[case::no_password("ann", "", json!({}), None)]
#[case::unknown("nobody", "changeme-ann", json!({}), None)]
#[case::a_pattern("*", "changeme-ann", json!({}), None)]
#[case::elsewhere("eve", "changeme-eve", json!({}), None)]
#[case::two("dup", "changeme-dup", json!({"userbase": ""}), None)]
#[case::the_first_place("dup", "changeme-dup", json!({"users": {"a": {"base": "ou=people"}, "b": {"base": "ou=other"}}}), Some("dup"))]
#[case::the_second_place("eve", "changeme-eve", json!({"users": {"a": {"base": "ou=people"}, "b": {"base": "ou=other"}}}), Some("eve"))]
#[case::all_places("dup", "changeme-dup", json!({"users": {"a": {"base": "ou=people"}, "b": {"base": "ou=other"}}, "search_all_bases": true}), None)]
#[tokio::test]
async fn a_user_of_the_directory_signs_in(
    #[case] name: &str,
    #[case] password: &str,
    #[case] more: Value,
    #[case] expected: Option<&str>,
) {
    let host = format!("127.0.0.1:{}", fake_port().await);
    let directories = there(&settings(&host, &more), None);
    let found = directories.sign_in("users", name, password).await;
    let found = found.expect("an answer").map(|(user, _)| user.name);
    assert_eq!(found.as_deref(), expected);
}

/// Without a password: for somebody who may act as the user.
#[rstest]
#[case::one("users", "ann", json!({}), Some("ann"))]
#[case::unknown("users", "nobody", json!({}), None)]
#[case::no_such_domain("others", "ann", json!({}), None)]
#[case::away("users", "ann", json!({"password": "wrong"}), None)]
#[tokio::test]
async fn a_user_is_found_by_name(
    #[case] domain: &str,
    #[case] name: &str,
    #[case] more: Value,
    #[case] expected: Option<&str>,
) {
    let host = format!("127.0.0.1:{}", fake_port().await);
    let directories = there(&settings(&host, &more), None);
    let found = directories.find(domain, name).await;
    assert_eq!(found.map(|user| user.name).as_deref(), expected);
}

async fn fake_port() -> u16 {
    Fake::start(None, false).await.port
}

/// Each answer is that of OpenSearch 3.10.1 for a directory of the same shape.
#[rstest]
#[case::direct(json!({}), &["admins"])]
#[case::nested(json!({"resolve_nested_roles": true}), &["admins", "all", "staff"])]
#[case::one_level(json!({"resolve_nested_roles": true, "max_nested_depth": 1}), &["admins", "staff"])]
#[case::an_end(json!({"resolve_nested_roles": true, "nested_role_filter": ["cn=staff,*"]}), &["admins", "staff"])]
#[case::dns(json!({"rolename": "dn"}), &["cn=admins,ou=groups"])]
#[case::by_name(json!({"rolesearch": "(member={1})"}), &["seven"])]
#[case::by_attribute(json!({"rolesearch": "(member={2})", "userroleattribute": "department"}), &["seven"])]
#[case::named(json!({"rolesearch_enabled": false, "userrolename": "memberOf, ou"}), &["by hand", "named"])]
#[case::named_dns(json!({"rolesearch_enabled": false, "userrolename": "memberOf", "rolename": "dn"}), &["cn=gone,ou=groups", "cn=named,ou=groups"])]
#[case::skipped(json!({"skip_users": ["ann"]}), &[])]
#[case::skipped_dn(json!({"skip_users": ["cn=Ann,*"]}), &[])]
#[case::two_places(json!({"roles": {"a": {"base": "ou=groups"}, "b": {"base": "ou=groups", "search": "(member={1})"}}}), &["admins", "seven"])]
#[tokio::test]
async fn the_directory_gives_roles(#[case] more: Value, #[case] expected: &[&str]) {
    let host = format!("127.0.0.1:{}", fake_port().await);
    let groups = settings(&host, &more);
    let directories = there(&settings(&host, &json!({})), Some(&groups));
    let found = directories.sign_in("users", "ann", "changeme-ann").await;
    let (user, entry) = found.expect("an answer").expect("ann");
    let user = directories.with_roles(user, Some(entry)).await;
    assert_eq!(user.backend_roles, expected);
}

#[tokio::test]
async fn users_from_elsewhere_get_roles_that_are_kept_for_an_hour() {
    let fake = Fake::start(None, false).await;
    let config = settings(&format!("127.0.0.1:{}", fake.port), &json!({}));
    let directories = there(&config, Some(&config));
    for _ in 0..2 {
        let ann = directories.with_roles(user("ann"), None).await;
        assert_eq!(ann.backend_roles, ["own", "admins"]);
        let nobody = directories.with_roles(user("nobody"), None).await;
        assert_eq!(nobody.backend_roles, ["own"]);
    }
    assert_eq!((fake.connections(), fake.searches()), (2, 3));

    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(600)).await;
    tokio::time::resume();
    directories.with_roles(user("ann"), None).await;
    assert_eq!(fake.connections(), 2);

    tokio::time::pause();
    tokio::time::advance(LONGEST).await;
    tokio::time::resume();
    directories.with_roles(user("ann"), None).await;
    assert_eq!(fake.connections(), 3);
}

#[tokio::test]
async fn a_directory_is_told_that_nothing_more_comes() {
    let fake = Fake::start(None, false).await;
    let config = settings(&format!("127.0.0.1:{}", fake.port), &json!({}));
    let directories = there(&config, Some(&config));
    directories.with_roles(user("ann"), None).await;
    for _ in 0..100 {
        if fake.goodbyes() > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!((fake.connections(), fake.goodbyes()), (1, 1));
}

#[tokio::test]
async fn the_next_server_answers_when_one_is_away() {
    let host = format!("127.0.0.1:{}", fake_port().await);
    let both = json!({"hosts": ["127.0.0.1:1", host]});
    let directories = there(&settings("", &both), None);
    let found = directories.sign_in("users", "ann", "changeme-ann").await;
    assert!(found.expect("an answer").is_some());
}

#[rstest]
#[case::nobody_there(json!({"hosts": ["127.0.0.1:1"]}), "127.0.0.1:1")]
#[case::refused(json!({"password": "wrong"}), "it refuses bind_dn")]
#[case::no_reader(json!({"bind_dn": null}), "rc=50")]
#[case::no_filter(json!({"usersearch": "(uid={0}"}), "filter")]
#[tokio::test]
async fn a_directory_that_cannot_say_is_away(#[case] more: Value, #[case] why: &str) {
    let host = format!("127.0.0.1:{}", fake_port().await);
    let config = settings(&host, &more);
    let directories = there(&config, Some(&config));
    let found = directories.sign_in("users", "ann", "changeme-ann").await;
    let Away(reason) = found.expect_err("no answer");
    assert!(reason.contains(why), "{reason}");
    let ann = directories.with_roles(user("ann"), None).await;
    assert_eq!(ann.backend_roles, ["own"], "she signs in without roles");
}

#[tokio::test]
async fn a_silent_directory_is_away() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = listener.local_addr().unwrap().to_string();
    let directories = there(&settings(&host, &json!({"response_timeout": 50})), None);
    let found = directories.sign_in("users", "ann", "changeme-ann").await;
    assert!(found.is_err());
}

/// The certificate names `localhost`.
#[rstest]
#[case::trusted("localhost", json!({}), true)]
#[case::another_name("127.0.0.1", json!({}), false)]
#[case::name_not_checked("127.0.0.1", json!({"verify_hostnames": false}), true)]
#[case::unknown_authority("localhost", json!({"pemtrustedcas_filepath": null}), false)]
#[tokio::test]
async fn a_directory_is_reached_over_tls(
    #[case] host: &str,
    #[case] more: Value,
    #[case] expected: bool,
    #[values(true, false)] at_once: bool,
) {
    let dir = tempfile::tempdir().unwrap();
    let certified = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let files = [dir.path().join("cert.pem"), dir.path().join("key.pem")];
    std::fs::write(&files[0], certified.cert.pem()).unwrap();
    std::fs::write(&files[1], certified.signing_key.serialize_pem()).unwrap();
    let acceptor = crate::tls::acceptor(&files[0], &files[1]).unwrap();
    let fake = Fake::start(Some(acceptor), at_once).await;
    let mut config = settings(
        &format!("{host}:{}", fake.port),
        &json!({"pemtrustedcas_filepath": "cert.pem"}),
    );
    config[if at_once {
        "enable_ssl"
    } else {
        "enable_start_tls"
    }] = json!(true);
    let config = settings(host, &merged(config, &more));
    let directories = directories(dir.path(), &config, None).expect("directories");
    let found = directories.sign_in("users", "ann", "changeme-ann").await;
    assert_eq!(found.is_ok_and(|found| found.is_some()), expected);
}

fn merged(mut config: Value, more: &Value) -> Value {
    for (name, value) in more.as_object().expect("settings") {
        config[name] = value.clone();
    }
    config
}

#[rstest]
#[case::of_users(true, "authc.users: cannot read pemtrustedcas_filepath")]
#[case::of_roles(false, "authz.groups: cannot read pemtrustedcas_filepath")]
fn a_missing_authority_stops_the_start(#[case] of_users: bool, #[case] why: &str) {
    let bad = json!({"enable_ssl": true, "pemtrustedcas_filepath": "none.pem"});
    let (users, groups) = if of_users {
        (bad, json!({}))
    } else {
        (json!({}), bad)
    };
    let refusal = directories(Path::new("/none"), &users, Some(&groups)).err();
    let refusal = refusal.expect("refused");
    assert!(refusal.contains(why), "{refusal}");
}

/// The server with users of the directory at `port` before its own.
fn server(port: u16) -> Fixture {
    let config = settings(&format!("127.0.0.1:{port}"), &json!({}));
    let backend = json!({"type": "ldap", "config": config});
    let basic = |challenge: bool| json!({"type": "basic", "challenge": challenge});
    let text = json!({"_meta": {"type": "config", "config_version": 2}, "config": {"dynamic": {
        "authc": {
            "people": {"order": 0, "http_authenticator": basic(false), "authentication_backend": backend},
            "own": {"order": 1, "http_authenticator": basic(true), "authentication_backend": {"type": "intern"}},
        },
        "authz": {"groups": {"authorization_backend": backend}},
    }}});
    fixture_with(&[("config.yml", text.to_string())], |_: AuditConfig| None)
}

#[tokio::test]
async fn the_api_takes_users_of_the_directory_and_remembers_them() {
    let fake = Fake::start(None, false).await;
    let fixture = server(fake.port);
    let info = |name: &str, password: &str| {
        let (header, value) = as_login(name, password);
        let request = fixture.server.get("/_plugins/_security/authinfo");
        request.add_header(header, value)
    };
    for _ in 0..3 {
        let answer = info("ann", "changeme-ann").await;
        answer.assert_status_ok();
        let answer: Value = answer.json();
        assert_eq!(answer["user_name"], "ann");
        assert_eq!(answer["backend_roles"], json!(["admins"]));
        let names = answer["custom_attribute_names"].as_array().expect("names");
        assert!(names.contains(&json!("attr.ldap.uid")), "{answer}");
    }
    assert_eq!(fake.connections(), 2, "one for the user, one for its roles");
    let wrong = info("ann", "changeme-bob").await;
    wrong.assert_status(StatusCode::UNAUTHORIZED);

    // An admin has it forget them (ADR 0364).
    let (header, value) = as_login("admin", "test-password");
    let cache = fixture.server.delete("/_plugins/_security/api/cache");
    cache.add_header(header, value).await.assert_status_ok();
    let before = fake.connections();
    info("ann", "changeme-ann").await.assert_status_ok();
    assert_eq!(fake.connections(), before + 2, "both are asked again");
}

/// Nobody can say whether the password was wrong; that of an internal user is known to be.
#[rstest]
#[case::perhaps_right("ann", StatusCode::OK)]
#[case::wrong("admin", StatusCode::UNAUTHORIZED)]
#[tokio::test]
async fn a_directory_that_is_away_locks_nobody_out(
    #[case] name: &str,
    #[case] expected: StatusCode,
) {
    let fixture = server(1);
    let from = |name: &str, password: &str| {
        let (header, value) = as_login(name, password);
        let request = fixture.server.get("/").add_header(header, value);
        request.add_header(PEER, "192.0.2.1:40000")
    };
    for _ in 0..=ALLOWED_TRIES {
        let answer = from(name, "wrong").await;
        answer.assert_status(StatusCode::UNAUTHORIZED);
    }
    let admin = from("admin", PASSWORD).await;
    admin.assert_status(expected);
}
