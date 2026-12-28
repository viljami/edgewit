use rstest::rstest;
use serde_json::{Value, json};

use super::{
    ApiToken, CreateRequest, IndexPermission, PREFIX, Settings, create, find, from_header, hash,
    is_token, revoke,
};

const NOW: i64 = 1_789_051_986_089;

fn request(name: &str, duration_seconds: i64) -> CreateRequest {
    CreateRequest {
        name: name.to_owned(),
        cluster_permissions: vec!["cluster_monitor".to_owned()],
        index_permissions: vec![IndexPermission {
            index_pattern: vec!["logs*".to_owned()],
            allowed_actions: vec!["read".to_owned()],
        }],
        duration_seconds,
    }
}

fn created(tokens: &[ApiToken], name: &str) -> (ApiToken, String) {
    let created = create(
        tokens,
        request(name, 86_400),
        Settings::default(),
        NOW,
        Some("admin".to_owned()),
    )
    .expect("created");
    (created.stored, created.token)
}

#[test]
fn a_new_token_is_shown_once_and_stored_as_its_hash() {
    let (stored, token) = created(&[], "test-token");

    assert!(token.starts_with(PREFIX));
    // `os_` and 32 bytes in unpadded URL-safe base64, as the plugin makes them.
    assert_eq!(token.len(), 3 + 43);
    assert_eq!(stored.token_hash, hash(&token));
    assert!(
        !serde_json::to_string(&stored)
            .expect("json")
            .contains(&token)
    );
    assert_eq!(stored.expires_at, NOW + 86_400_000);
    assert_eq!(stored.id.len(), 20);
    assert_eq!(
        find(std::slice::from_ref(&stored), &token, NOW),
        Some(&stored)
    );
}

#[test]
fn the_hash_is_the_base64_of_the_sha256() {
    // Python: base64.b64encode(hashlib.sha256(b"os_test").digest())
    assert_eq!(
        hash("os_test"),
        "WWDP3F8/UinMW/E0dpFrFVtSe+cfh98N+y6ibePhLY0="
    );
}

#[rstest]
#[case::tampered(|token: &str| token[..token.len() - 1].to_owned(), NOW)]
#[case::expired(str::to_owned, NOW + 86_400_001)]
fn a_token_that_is_not_live_signs_nobody_in(#[case] change: fn(&str) -> String, #[case] at: i64) {
    let (stored, token) = created(&[], "test-token");

    assert_eq!(find(&[stored], &change(&token), at), None);
}

#[test]
fn a_revoked_token_signs_nobody_in_and_its_name_can_be_taken_again() {
    let (stored, token) = created(&[], "test-token");
    let id = stored.id.clone();
    let mut tokens = vec![stored];

    revoke(&mut tokens, &id, NOW + 1).expect("revoked");

    assert_eq!(tokens[0].revoked_at, Some(NOW + 1));
    assert_eq!(find(&tokens, &token, NOW + 2), None);
    assert_eq!(tokens[0].listed()["revoked_at"], NOW + 1);
    assert!(created(&tokens, "test-token").1.starts_with(PREFIX));
}

#[test]
fn revoking_an_unknown_id_fails_as_the_plugin_fails() {
    assert_eq!(
        revoke(&mut [], "nope", NOW),
        Err((
            500,
            "Failed to delete token: [nope]: document missing".to_owned()
        ))
    );
}

#[rstest]
#[case::no_name("", 60, 400, "Token name is required.")]
#[case::bad_name(
    "my token",
    60,
    400,
    "Token name must contain only alphanumeric characters, hyphens, and underscores."
)]
#[case::taken("taken", 60, 400, "A token with name 'taken' already exists.")]
#[case::negative("ok", -1, 400, "Token duration must be positive.")]
#[case::too_long(
    "ok",
    7_776_001,
    400,
    "Token duration exceeds the maximum allowed duration of 7776000 seconds."
)]
#[case::never_expiring(
    "ok",
    0,
    400,
    "Non-expiring tokens are not allowed. Maximum duration is 7776000 seconds."
)]
fn creating_is_refused_as_the_plugin_refuses(
    #[case] name: &str,
    #[case] duration: i64,
    #[case] status: u16,
    #[case] message: &str,
) {
    let (taken, _) = created(&[], "taken");

    let refused = create(
        &[taken],
        request(name, duration),
        Settings::default(),
        NOW,
        None,
    );

    assert_eq!(refused.map(|_| ()), Err((status, message.to_owned())));
}

#[test]
fn a_token_may_live_as_long_as_the_maximum() {
    let made = create(
        &[],
        request("ok", 7_776_000),
        Settings::default(),
        NOW,
        None,
    );

    let made = made.expect("created").stored;
    assert_eq!(made.expires_at, NOW + 7_776_000_000);
}

#[test]
fn the_most_tokens_counts_revoked_ones() {
    let settings = Settings {
        max_tokens: 1,
        ..Settings::default()
    };
    let (mut first, _) = created(&[], "first");
    first.revoked_at = Some(NOW);

    let refused = create(&[first], request("second", 60), settings, NOW, None);

    assert_eq!(
        refused.map(|_| ()),
        Err((
            429,
            "Maximum limit of 1 API tokens reached. Please delete existing tokens before creating new ones."
                .to_owned()
        ))
    );
}

#[test]
fn without_a_maximum_a_token_may_never_expire() {
    let settings = Settings {
        max_duration_seconds: 0,
        ..Settings::default()
    };

    let made = create(&[], request("forever", 0), settings, NOW, None).expect("created");

    assert_eq!(made.stored.expires_at, 0);
    assert!(made.stored.is_live(i64::MAX));
}

#[rstest]
#[case::unknown_field(json!({"name": "x", "foo": 1}), "Invalid request: [create_api_token_request] unknown field [foo]")]
#[case::bad_duration(json!({"name": "x", "duration_seconds": "soon"}), "Invalid request: [create_api_token_request] failed to parse field [duration_seconds]")]
#[case::no_name(json!({"duration_seconds": 60}), "Invalid request: Required [name]")]
fn a_request_that_does_not_parse_is_refused(#[case] body: Value, #[case] message: &str) {
    assert_eq!(CreateRequest::parse(&body), Err((400, message.to_owned())));
}

#[test]
fn a_request_parses_as_the_plugin_reads_it() {
    let body = json!({
        "name": "test-token",
        "duration_seconds": 86_400,
        "cluster_permissions": ["cluster_monitor"],
        "index_permissions": [{"index_pattern": ["logs*"], "allowed_actions": ["read"]}]
    });

    assert_eq!(
        CreateRequest::parse(&body),
        Ok(request("test-token", 86_400))
    );
}

#[test]
fn a_token_runs_as_its_own_user_with_its_own_role() {
    let (stored, _) = created(&[], "pipeline");

    let role = stored.role();

    assert_eq!(stored.user().name, "token:pipeline");
    assert!(is_token(&stored.user()));
    assert_eq!(role.cluster_permissions, ["cluster_monitor"]);
    assert_eq!(role.index_permissions[0].index_patterns, ["logs*"]);
    assert_eq!(role.index_permissions[0].allowed_actions, ["read"]);
}

#[rstest]
#[case::plugin_case("ApiKey os_abc", Some("os_abc"))]
#[case::any_case("apikey   os_abc ", Some("os_abc"))]
#[case::basic("Basic YWRtaW46YWRtaW4=", None)]
#[case::without_prefix("ApiKey abc", None)]
fn the_header_names_a_token(#[case] header: &str, #[case] token: Option<&str>) {
    assert_eq!(from_header(header), token);
}
