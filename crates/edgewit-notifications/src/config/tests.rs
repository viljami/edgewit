use rstest::rstest;
use serde_json::{Value, json};

use super::*;

const HOOK: &str = "https://hooks.slack.com/services/T/B/changeme";

fn config(kind: &str, body: &Value) -> Value {
    json!({"name": "a", "description": "d", "config_type": kind, "is_enabled": false, kind: body})
}

/// As the plugin of OpenSearch 3.10.1 shows them again.
#[rstest]
#[case("slack", json!({"url": HOOK}))]
#[case("slack", json!({"url": "https://hooks.gov-slack.com/services/x"}))]
#[case("chime", json!({"url": "https://hooks.chime.aws/incomingwebhooks/x?token=changeme"}))]
#[case("microsoft_teams", json!({"url": "https://x.webhook.office.com/webhookb2/a"}))]
#[case("microsoft_teams", json!({"url": "https://webhook.office.com/a"}))]
#[case("webhook", json!({"url": "http://a:8080/b?c=d", "header_params": {"X-A": "b"}, "method": "PUT"}))]
#[case("webhook", json!({"url": "http://a:8080/b", "header_params": {}, "method": "PATCH"}))]
#[case("email", json!({"email_account_id": "s", "recipient_list": [{"recipient": "a@b.c"}], "email_group_id_list": ["g"]}))]
#[case("smtp_account", json!({"host": "mail.example", "port": 587, "method": "start_tls", "from_address": "a@b.c"}))]
#[case("smtp_account", json!({"host": "mail.example", "port": 465, "method": "ssl", "from_address": "a@b.c"}))]
#[case("smtp_account", json!({"host": "::1", "port": 25, "method": "none", "from_address": "a@b.c"}))]
#[case("email_group", json!({"recipient_list": [{"recipient": "a.b+c@d-e.f"}, {"recipient": "b@b.c"}]}))]
fn a_configuration_is_shown_as_it_was_given(#[case] kind: &str, #[case] body: Value) {
    let given = config(kind, &body);
    let parsed = Config::parse(&given).expect("a configuration");
    assert_eq!(parsed.render(), given);
    assert_eq!(
        parsed.body.is_channel(),
        !matches!(kind, "smtp_account" | "email_group")
    );
}

#[test]
fn what_is_left_out_has_defaults() {
    let given =
        json!({"name": "a", "config_type": "webhook", "webhook": {"url": "http://a/"}, "other": 1});
    let shown = Config::parse(&given).expect("a configuration").render();
    let expected = json!({"name": "a", "description": "", "config_type": "webhook", "is_enabled": true,
        "webhook": {"url": "http://a/", "header_params": {}, "method": "POST"}});
    assert_eq!(shown, expected);

    let given = config("email", &json!({"email_account_id": "s"}));
    let shown = Config::parse(&given).expect("a configuration").render();
    let expected =
        json!({"email_account_id": "s", "recipient_list": [], "email_group_id_list": []});
    assert_eq!(shown["email"], expected);
}

/// The answers of OpenSearch 3.10.1, but for a method it only refuses when it sends, and a URL without a scheme, which
/// it answers with a 500.
#[rstest]
#[case(json!(null), 400, "name field absent")]
#[case(json!({"name": ""}), 400, "name is null or empty")]
#[case(json!({"name": 1}), 400, "name must be a text")]
#[case(json!({"name": "a"}), 400, "config_type field absent")]
#[case(json!({"name": "a", "config_type": "x"}), 406, "NotificationConfig with type NONE is not acceptable")]
#[case(json!({"name": "a", "config_type": "sns"}), 406, "NotificationConfig with type sns is not supported by Edgewit")]
#[case(json!({"name": "a", "config_type": "slack", "webhook": {}}), 400, "ConfigType: slack and data doesn't match")]
#[case(json!({"name": "a", "config_type": "slack", "slack": {"url": HOOK}, "is_enabled": 1}), 400, "is_enabled must be true or false")]
fn a_configuration_needs_a_name_and_a_type(
    #[case] given: Value,
    #[case] status: u16,
    #[case] why: &str,
) {
    let refusal = Config::parse(&given).expect_err("refused");
    assert_eq!((refusal.status, refusal.reason.as_str()), (status, why));
}

const SLACK: &str = "Wrong Slack url. Should contain \"hooks.slack.com/services/\" or \"hooks.gov-slack.com/services/\"";
const CHIME: &str =
    "Wrong Chime url. Should contain \"hooks.chime.aws/incomingwebhooks/\" and \"?token=\"";
const TEAMS: &str = "Wrong Microsoft Teams URL. Allowed domains: webhook.office.com, powerplatform.com, logic.azure.com";
const URL: &str = "Invalid URL or unsupported";
const PORT: &str = "port should be positive value";
const HOST: &str = "host is not the name or the address of a server";
const MAIL: &str = "Invalid email address";

#[rstest]
#[case("webhook", json!({}), "url field absent")]
#[case("webhook", json!({"url": null}), "url field absent")]
#[case("webhook", json!({"url": "a"}), URL)]
#[case("webhook", json!({"url": "/a"}), URL)]
#[case("webhook", json!({"url": "ftp://a/b"}), URL)]
#[case("webhook", json!({"url": "http://a:b@c/"}), URL)]
#[case("webhook", json!({"url": "http://a/", "method": "GET"}), "Invalid method supplied. Only POST, PUT and PATCH are allowed")]
#[case("webhook", json!({"url": "http://a/", "header_params": {"a b": "c"}}), "header_params has a header that cannot be sent: \"a b\"")]
#[case("webhook", json!({"url": "http://a/", "header_params": {"a": "b\r\nc: d"}}), "header_params has a header that cannot be sent: \"a\"")]
#[case("slack", json!({"url": "http://hooks.slack.com/services/x"}), SLACK)]
#[case("slack", json!({"url": "https://a/hooks.slack.com/services/"}), SLACK)]
#[case("slack", json!({"url": "https://hooks.slack.com/x"}), SLACK)]
#[case("chime", json!({"url": "https://a/incomingwebhooks/x?token=y"}), CHIME)]
#[case("chime", json!({"url": "https://hooks.chime.aws/x?token=y"}), CHIME)]
#[case("chime", json!({"url": "https://hooks.chime.aws/incomingwebhooks/x"}), CHIME)]
#[case("microsoft_teams", json!({"url": "https://awebhook.office.com/"}), TEAMS)]
#[case("microsoft_teams", json!({"url": "http://a.webhook.office.com/"}), TEAMS)]
#[case("email", json!({}), "email_account_id field absent")]
#[case("email", json!({"email_account_id": "a", "email_group_id_list": [1]}), "email_group_id_list holds ids")]
#[case("email_group", json!({}), "recipient_list field absent")]
#[case("email_group", json!({"recipient_list": ["a@b.c"]}), "recipient_list holds objects with a recipient")]
#[case("email_group", json!({"recipient_list": [{}]}), "recipient field absent")]
#[case("smtp_account", json!({}), "host field absent")]
#[case("smtp_account", json!({"host": ""}), HOST)]
#[case("smtp_account", json!({"host": "a/b"}), HOST)]
#[case("smtp_account", json!({"host": "a"}), "port field absent")]
#[case("smtp_account", json!({"host": "a", "port": 0}), PORT)]
#[case("smtp_account", json!({"host": "a", "port": 65536}), PORT)]
#[case("smtp_account", json!({"host": "a", "port": 25}), "method field absent")]
#[case("smtp_account", json!({"host": "a", "port": 25, "method": "tls"}), "method must be one of none, ssl, start_tls")]
#[case("smtp_account", json!({"host": "a", "port": 25, "method": "ssl"}), "from_address field absent")]
#[case("smtp_account", json!({"host": "a", "port": 25, "method": "ssl", "from_address": "a"}), MAIL)]
fn a_body_that_cannot_work_is_refused(#[case] kind: &str, #[case] body: Value, #[case] why: &str) {
    let refusal = Config::parse(&config(kind, &body)).expect_err("refused");
    assert_eq!((refusal.status, refusal.reason.as_str()), (400, why));
}

/// Whatever ends a line or an address would add commands or headers to a mail.
#[rstest]
fn an_address_cannot_hold_more_than_an_address(
    #[values(
        "a",
        "@b.c",
        "a@b",
        "a@b..c",
        "a@.b",
        "a@b.",
        "a b@c.d",
        "a@b.c>",
        "a@b.c\r\nDATA",
        "a@b@c.d",
        "a\n@b.c"
    )]
    text: &str,
) {
    let group = config(
        "email_group",
        &json!({"recipient_list": [{"recipient": text}]}),
    );
    assert_eq!(Config::parse(&group), Err(Refusal::bad(MAIL)));
}
