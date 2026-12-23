use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    Refusal,
    channels::tests::{channels, hook},
};

fn params(query: &str) -> Vec<(String, String)> {
    let pairs = query.split('&').filter(|pair| !pair.is_empty());
    let pairs = pairs.map(|pair| pair.split_once('=').expect("a parameter"));
    pairs
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

fn ids(answer: &Value) -> Vec<&str> {
    let list = answer["config_list"].as_array().expect("a list");
    list.iter()
        .map(|one| one["config_id"].as_str().expect("an id"))
        .collect()
}

#[rstest]
#[case::oldest_change_first("", &["hook", "server", "group", "mail"])]
#[case("config_id=hook", &["hook"])]
#[case("config_id_list=mail,hook", &["hook", "mail"])]
#[case("config_type=webhook,email", &["hook", "mail"])]
#[case("config_type=other", &[])]
#[case("is_enabled=false", &[])]
#[case("is_enabled=true&name=ops", &["hook", "mail"])]
#[case("name=OPS&config_type=email", &["mail"])]
#[case("name=other%20team", &[])]
#[case("name=other team", &["group"])]
#[case("description=ops", &[])]
#[case("webhook.url=ops", &["hook"])]
#[case("smtp_account.host=mail", &["server"])]
#[case("email.email_group_id_list=group", &["mail"])]
#[case("email_group.recipient_list.recipient=x@y.z", &["group"])]
#[case("query=example", &["server"])]
#[case("text_query=y.z", &["group"])]
#[case("created_time_ms=2..3", &["server", "group"])]
#[case("created_time_ms=2", &["server"])]
#[case("last_updated_time_ms=4..9", &["mail"])]
#[case("sort_field=name", &["mail", "hook", "server", "group"])]
#[case("sort_field=name&sort_order=desc", &["group", "server", "hook", "mail"])]
#[case("sort_field=config_type&sort_order=asc", &["mail", "group", "server", "hook"])]
#[case("sort_field=created_time_ms&sort_order=desc", &["mail", "group", "server", "hook"])]
#[case("sort_field=is_enabled", &["group", "hook", "mail", "server"])]
#[case("sort_field=description", &["group", "hook", "mail", "server"])]
#[case("other=x", &["hook", "server", "group", "mail"])]
fn a_list_shows_what_is_asked_for(#[case] query: &str, #[case] expected: &[&str]) {
    let answer = channels().list(&params(query)).expect("a list");
    assert_eq!(ids(&answer), expected);
    assert_eq!(answer["total_hits"], expected.len());
}

#[test]
fn a_list_can_be_read_in_parts() {
    let answer = channels()
        .list(&params("from_index=1&max_items=2"))
        .expect("a list");
    assert_eq!(ids(&answer), ["server", "group"]);
    assert_eq!(
        (&answer["start_index"], &answer["total_hits"]),
        (&json!(1), &json!(4))
    );
}

#[test]
fn a_change_moves_a_channel_to_the_end() {
    let mut channels = channels();
    channels.update("hook", hook("a"), 9).expect("changed");
    let last = |query| {
        ids(&channels.list(&params(query)).expect("a list"))
            .last()
            .map(|id| (*id).to_owned())
    };
    assert_eq!(last("").as_deref(), Some("hook"));
    assert_eq!(last("sort_field=created_time_ms").as_deref(), Some("mail"));
}

#[test]
fn one_is_shown_as_a_list_of_one() {
    let answer = channels().show("hook").expect("the channel");
    let config = json!({"name": "ops", "description": "", "config_type": "webhook", "is_enabled": true,
        "webhook": {"url": "http://ops/in", "header_params": {}, "method": "POST"}});
    let expected = json!({"start_index": 0, "total_hits": 1, "total_hit_relation": "eq", "config_list": [
        {"config_id": "hook", "last_updated_time_ms": 1, "created_time_ms": 1, "config": config}]});
    assert_eq!(answer, expected);
    let refusal = channels().show("other").expect_err("refused");
    assert_eq!(
        (refusal.status, refusal.reason.as_str()),
        (404, "NotificationConfig other not found")
    );
}

/// A webhook's URL often is all that is needed to post there.
#[test]
fn features_show_channels_without_their_addresses() {
    let mut channels = channels();
    channels.update("hook", hook("ops"), 9).expect("changed");
    let expected = json!({"start_index": 0, "total_hits": 2, "total_hit_relation": "eq", "channel_list": [
        {"config_id": "mail", "name": "Mail to ops", "description": "", "config_type": "email", "is_enabled": true},
        {"config_id": "hook", "name": "ops", "description": "", "config_type": "webhook", "is_enabled": true}]});
    assert_eq!(channels.features(), expected);
}

#[rstest]
#[case("config_id_list=hook,a", 404, "NotificationConfig [a] not found")]
#[case("sort_field=x", 406, "Sort on x not acceptable")]
#[case("max_items=0", 400, "Validation Failed: 1: maxItems is not +ve;")]
#[case("max_items=-1", 400, "Validation Failed: 1: maxItems is not +ve;")]
#[case("from_index=x", 400, "[from_index] must be a number, got [x]")]
#[case("created_time_ms=x..2", 400, "[x..2] is no time or span of times")]
fn a_parameter_that_cannot_be_used_is_refused(
    #[case] query: &str,
    #[case] status: u16,
    #[case] why: &str,
) {
    let refusal: Refusal = channels().list(&params(query)).expect_err("refused");
    assert_eq!((refusal.status, refusal.reason.as_str()), (status, why));
    let is_validation = refusal.kind == "action_request_validation_exception";
    assert_eq!(is_validation, why.starts_with("Validation Failed"));
}
