use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::config::Config;

fn body(kind: &str, body: &Value) -> Body {
    let config = json!({"name": "a", "config_type": kind, kind: body});
    Config::parse(&config).expect("a configuration").body
}

fn message() -> Message {
    Message {
        title: "Disk".to_owned(),
        text: "90 % \"full\"".to_owned(),
    }
}

/// What OpenSearch 3.10.1 sends, but for the `type` that Microsoft asks for around a card.
#[rstest]
#[case("slack", "https://hooks.slack.com/services/x", json!({"text": "Disk\n\n90 % \"full\""}))]
#[case("chime", "https://hooks.chime.aws/incomingwebhooks/x?token=y", json!({"Content": "Disk\n\n90 % \"full\""}))]
#[case("microsoft_teams", "https://a.webhook.office.com/b", json!({"type": "message", "attachments": [{
    "contentType": "application/vnd.microsoft.card.adaptive",
    "content": {"type": "AdaptiveCard", "version": "1.2", "body": [
        {"type": "TextBlock", "text": "Disk", "weight": "Bolder", "color": "Attention"},
        {"type": "TextBlock", "text": "90 % \"full\"", "wrap": true}]}}]}))]
fn a_chat_gets_title_and_text(#[case] kind: &str, #[case] url: &str, #[case] expected: Value) {
    let request = message()
        .request(&body(kind, &json!({"url": url})))
        .expect("a request");
    assert_eq!(
        (request.method.as_str(), request.url.to_string().as_str()),
        ("POST", url)
    );
    assert_eq!(
        request.headers["content-type"],
        "application/json; charset=UTF-8"
    );
    let sent: Value = serde_json::from_str(&request.body).expect("JSON");
    assert_eq!(sent, expected);
}

#[test]
fn a_webhook_gets_the_text_alone() {
    let hook = json!({"url": "http://a/b?c=d"});
    let request = message()
        .request(&body("webhook", &hook))
        .expect("a request");
    assert_eq!(request.body, "90 % \"full\"");
    assert_eq!(request.method, "POST");
    assert_eq!(request.headers["content-type"], "text/plain; charset=UTF-8");

    let headers = json!({"Content-Type": "application/json", "X-Key": "changeme"});
    let hook = json!({"url": "http://a/b?c=d", "method": "PUT", "header_params": headers});
    let request = message()
        .request(&body("webhook", &hook))
        .expect("a request");
    assert_eq!(
        (request.method.as_str(), request.url.to_string().as_str()),
        ("PUT", "http://a/b?c=d")
    );
    assert_eq!(request.headers.len(), 2);
    assert_eq!(request.headers["content-type"], "application/json");
    assert_eq!(request.headers["x-key"], "changeme");
}

#[test]
fn a_mail_channel_gets_no_request() {
    let mail = body("email", &json!({"email_account_id": "a"}));
    assert_eq!(message().request(&mail), None);
}

#[test]
fn a_mail_has_headers_and_text() {
    let mail = message().mail(
        "from@a.example",
        "to@b.example",
        "Wed, 23 Dec 2026 18:01:34 +0000",
        "1",
    );
    let expected = "Date: Wed, 23 Dec 2026 18:01:34 +0000\r\n\
        From: from@a.example\r\n\
        To: to@b.example\r\n\
        Message-ID: <1@a.example>\r\n\
        Subject: Disk\r\n\
        MIME-Version: 1.0\r\n\
        Content-Type: text/plain; charset=UTF-8\r\n\
        Content-Transfer-Encoding: base64\r\n\
        \r\n\
        OTAgJSAiZnVsbCI=\r\n";
    assert_eq!(mail, expected);
}

#[test]
fn a_long_text_is_cut_into_lines() {
    let message = Message {
        title: String::new(),
        text: "ä".repeat(100),
    };
    let mail = message.mail("a@b.c", "a@b.c", "", "");
    let (_, text) = mail.split_once("\r\n\r\n").expect("a text");
    let lengths: Vec<usize> = text.lines().map(str::len).collect();
    assert_eq!(lengths, [76, 76, 76, 40]);
    let text = STANDARD.decode(text.replace("\r\n", "")).expect("base64");
    assert_eq!(text, message.text.as_bytes());
}

#[rstest]
#[case::short("Disk full on a~b", "Disk full on a~b")]
#[case::sixty(&"a".repeat(60), &"a".repeat(60))]
#[case::another_language("Levy täynnä", "=?UTF-8?B?TGV2eSB0w6R5bm7DpA==?=")]
#[case::another_header("a\r\nBcc: b@c.d", "=?UTF-8?B?YQ0KQmNjOiBiQGMuZA==?=")]
#[case::like_an_encoded_word("=?x?=", "=?UTF-8?B?PT94Pz0=?=")]
fn a_title_fits_in_a_header(#[case] title: &str, #[case] expected: &str) {
    assert_eq!(subject(title), expected);
}

#[test]
fn a_long_title_is_several_words() {
    let title = "ä".repeat(50);
    let encoded = subject(&title);
    let words: Vec<&str> = encoded.split("\r\n ").collect();
    assert_eq!(words.len(), 3);
    let mut decoded = Vec::new();
    for word in words {
        assert!(word.len() <= 75, "{word}");
        let text = word
            .strip_prefix("=?UTF-8?B?")
            .and_then(|word| word.strip_suffix("?="));
        let text = STANDARD
            .decode(text.expect("an encoded word"))
            .expect("base64");
        decoded.push(String::from_utf8(text).expect("whole characters"));
    }
    assert_eq!(decoded.concat(), title);
}

#[test]
fn a_word_holds_forty_five_bytes() {
    assert_eq!(subject(&"a".repeat(90)).split("\r\n ").count(), 2);
    assert_eq!(subject(&"a".repeat(91)).split("\r\n ").count(), 3);
}
