use rstest::rstest;
use serde_json::{Value, json};

use super::*;

pub(super) fn config(name: &str, kind: &str, body: &Value) -> Config {
    Config::parse(&json!({"name": name, "config_type": kind, kind: body})).expect("a configuration")
}

pub(super) fn hook(name: &str) -> Config {
    config(
        name,
        "webhook",
        &json!({"url": format!("http://{name}/in")}),
    )
}

/// A webhook, a mail server, a group and a mail channel of both, made at 1, 2, 3 and 4.
pub(super) fn channels() -> Channels {
    let mut channels = Channels::default();
    let server =
        json!({"host": "mail.example", "port": 25, "method": "none", "from_address": "a@b.c"});
    let mail = json!({"email_account_id": "server", "email_group_id_list": ["group"]});
    let all = [
        ("hook", hook("ops")),
        ("server", config("post", "smtp_account", &server)),
        (
            "group",
            config(
                "team",
                "email_group",
                &json!({"recipient_list": [{"recipient": "x@y.z"}]}),
            ),
        ),
        ("mail", config("Mail to ops", "email", &mail)),
    ];
    for (now, (id, config)) in (1..).zip(all) {
        channels
            .create(id, config, Vec::new(), now)
            .expect("created");
    }
    channels
}

#[test]
fn channels_are_stored_as_they_are() {
    let channels = channels();
    let text = serde_json::to_string(&channels).expect("JSON");
    assert_eq!(
        serde_json::from_str::<Channels>(&text).expect("channels"),
        channels
    );
    let wrong = text.replace("http://ops/in", "ftp://ops");
    let error = serde_json::from_str::<Channels>(&wrong).expect_err("refused");
    assert!(
        error.to_string().contains("Invalid URL or unsupported"),
        "{error}"
    );
}

#[test]
fn a_change_keeps_when_it_was_made() {
    let mut channels = channels();
    channels.update("hook", hook("new"), 9).expect("changed");
    let entry = channels.get("hook").expect("the channel");
    assert_eq!(
        (entry.created, entry.updated, entry.config.name.as_str()),
        (1, 9, "new")
    );
}

/// The answers of OpenSearch 3.10.1.
#[test]
fn what_does_not_fit_the_others_is_refused() {
    let refused = |result: Result<(), Refusal>, status: u16, why: &str| {
        let refusal = result.expect_err("refused");
        assert_eq!((refusal.status, refusal.reason.as_str()), (status, why));
    };
    let mut channels = channels();
    let taken = "Document version conflict putting hook in index .opensearch-notifications-config";
    refused(
        channels.create("hook", hook("a"), Vec::new(), 9),
        409,
        taken,
    );
    refused(
        channels.update("other", hook("a"), 9),
        404,
        "NotificationConfig other not found",
    );
    let kind = "Config type cannot be changed after creation";
    refused(channels.update("mail", hook("a"), 9), 409, kind);

    let mail = |account: &str, groups: &[&str]| {
        config(
            "a",
            "email",
            &json!({"email_account_id": account, "email_group_id_list": groups}),
        )
    };
    let wrong =
        |id: &str| format!("configId {id} is not a valid email group ID or email account ID");
    refused(
        channels.create("a", mail("x", &["group", "y"]), Vec::new(), 9),
        404,
        "Config IDs not found:[x, y]",
    );
    refused(
        channels.create("a", mail("hook", &[]), Vec::new(), 9),
        406,
        &wrong("hook"),
    );
    refused(
        channels.create("a", mail("group", &[]), Vec::new(), 9),
        406,
        &wrong("group"),
    );
    refused(
        channels.update("mail", mail("server", &["server"]), 9),
        406,
        &wrong("server"),
    );
    assert_eq!(channels, self::channels());
}

#[test]
fn channels_are_deleted_together_or_not_at_all() {
    let mut channels = channels();
    let refusal = channels.delete(&["hook", "a", "b"]).expect_err("refused");
    assert_eq!(
        (refusal.status, refusal.reason.as_str()),
        (404, "NotificationConfig [a, b] not found")
    );
    let refusal = channels.delete(&["a"]).expect_err("refused");
    assert_eq!(refusal.reason, "NotificationConfig a not found");
    assert!(channels.get("hook").is_some());

    let answer = channels.delete(&["hook", "group"]).expect("deleted");
    assert_eq!(
        answer,
        json!({"delete_response_list": {"hook": "OK", "group": "OK"}})
    );
    assert!(channels.get("hook").is_none() && channels.get("group").is_none());
    assert!(channels.get("mail").is_some());
}

#[rstest]
#[case(json!({}), Ok(None))]
#[case(json!({"config_id": "a-B_1"}), Ok(Some("a-B_1")))]
#[case(json!({"config_id": "a b!"}), Err("Invalid characters in id :  !"))]
#[case(json!({"config_id": ""}), Err("Invalid characters in id : "))]
fn a_request_may_name_the_id(#[case] body: Value, #[case] expected: Result<Option<&str>, &str>) {
    assert_eq!(requested_id(&body), expected.map_err(Refusal::bad));
}

#[test]
fn a_request_holds_a_configuration() {
    assert_eq!(
        requested(&json!({})),
        Err(Refusal::bad("config field absent"))
    );
    let body = json!({"config": hook("a").render()});
    assert_eq!(requested(&body), Ok(hook("a")));
}
