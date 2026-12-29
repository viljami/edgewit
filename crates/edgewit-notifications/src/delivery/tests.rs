use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::channels::Channels;

fn channels() -> Channels {
    let config = json!({"name": "Mail to ops", "config_type": "email", "email": {"email_account_id": "ops"}});
    let channels =
        json!({"mail": {"created_time_ms": 1, "last_updated_time_ms": 1, "config": config}});
    serde_json::from_value(channels).expect("channels")
}

/// A message `title` to the channel `mail`.
fn about(title: &str) -> Source {
    Source::new(title.to_owned(), "mail".to_owned())
}

fn mail(statuses: &[u16]) -> Delivery {
    let channels = channels();
    let mails = statuses.iter().zip(["a@b.c", "d@b.c"]);
    let mails = mails.map(|(code, to)| (to.to_owned(), Status::new(*code, code.to_string())));
    Delivery::new("mail", channels.get("mail"), Status::new(0, "")).with_mails(mails.collect())
}

#[rstest]
#[case(&[200, 200], 200, "Success")]
#[case(&[200, 502], 207, "Errors")]
#[case(&[502, 200], 207, "Errors")]
#[case(&[502, 503], 502, "502")]
#[case(&[], 400, "the channel has no recipients")]
fn the_mails_say_how_a_message_went(
    #[case] statuses: &[u16],
    #[case] code: u16,
    #[case] text: &str,
) {
    let delivery = mail(statuses);
    assert_eq!(delivery.status, Status::new(code, text));
    assert_eq!(delivery.answer(&about("t")).is_ok(), code == 200);
}

/// The answers of OpenSearch 3.10.1.
#[test]
fn an_answer_names_the_channel_and_each_address() {
    let status = |code: &str, text: &str| json!({"status_code": code, "status_text": text});
    let answer = mail(&[200, 200])
        .answer(&about("Test"))
        .expect("it arrived");
    let sent = json!([{"recipient": "a@b.c", "delivery_status": status("200", "200")},
        {"recipient": "d@b.c", "delivery_status": status("200", "200")}]);
    let expected = json!({
        "event_source": {"title": "Test", "reference_id": "mail", "severity": "info", "tags": []},
        "status_list": [{"config_id": "mail", "config_type": "email", "config_name": "Mail to ops",
            "email_recipient_status": sent, "delivery_status": status("200", "Success")}]});
    assert_eq!(answer, expected);

    let gone = Delivery::new("x", None, Status::new(404, "Channel x not found"));
    let refusal = gone.answer(&about("Test")).expect_err("it did not arrive");
    assert_eq!((refusal.status, refusal.kind), (404, "status_exception"));
    let reason: Value = serde_json::from_str(&refusal.reason).expect("JSON");
    let expected = json!({"event_status_list": [{"config_id": "x", "config_type": "none", "config_name": "invalid-config",
        "email_recipient_status": [], "delivery_status": status("404", "Channel x not found")}]});
    assert_eq!(reason, expected);
}

#[rstest]
#[case(200, true)]
#[case(204, true)]
#[case(207, false)]
#[case(199, false)]
#[case(300, false)]
fn only_some_statuses_are_a_success(#[case] code: u16, #[case] success: bool) {
    assert_eq!(Status::new(code, "").is_success(), success);
}
