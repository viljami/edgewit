//! Messages to servers of this process: over HTTP and HTTPS, and as mails, encrypted or not.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use axum::{Router, http::StatusCode, response::IntoResponse as _};
use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::{
    io::{AsyncBufReadExt as _, AsyncRead, AsyncWrite, AsyncWriteExt as _, BufReader},
    net::{TcpListener, TcpStream},
};
use tokio_rustls::TlsAcceptor;

use super::*;
use crate::config::{
    audit::Secret,
    notifications::{Account, Notifications},
};

/// What a server heard.
type Heard = Arc<Mutex<String>>;

/// A certificate for `localhost`, in PEM files.
struct Certificate {
    file: PathBuf,
    acceptor: TlsAcceptor,
    _dir: TempDir,
}

fn certificate() -> Certificate {
    let dir = tempfile::tempdir().expect("a directory");
    let certified = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).expect("cert");
    let (file, key) = (dir.path().join("cert.pem"), dir.path().join("key.pem"));
    std::fs::write(&file, certified.cert.pem()).expect("written");
    std::fs::write(&key, certified.signing_key.serialize_pem()).expect("written");
    Certificate {
        acceptor: crate::tls::acceptor(&file, &key).expect("an acceptor"),
        file,
        _dir: dir,
    }
}

async fn listener() -> (TcpListener, u16) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let port = listener.local_addr().expect("an address").port();
    (listener, port)
}

/// A web server that keeps what it hears. `/moved` leads elsewhere, `/broken` fails.
fn web() -> (Router, Heard) {
    let heard = Heard::default();
    let kept = Arc::clone(&heard);
    let app = Router::new().fallback(move |request: axum::extract::Request| async move {
        let path = request.uri().path().to_owned();
        let first = format!(
            "{} {} {:?}\n",
            request.method(),
            request.uri(),
            request.headers()
        );
        let body = axum::body::to_bytes(request.into_body(), 1 << 20).await;
        let body = String::from_utf8_lossy(&body.expect("a body")).into_owned();
        kept.lock().expect("lock").push_str(&(first + &body));
        match path.as_str() {
            "/moved" => (StatusCode::FOUND, [("location", "/")], "").into_response(),
            "/broken" => (StatusCode::BAD_GATEWAY, "a secret of the server").into_response(),
            _ => StatusCode::CREATED.into_response(),
        }
    });
    (app, heard)
}

/// A mail server that takes no mail for `bad@…`. It is encrypted once it was asked, or from the start.
async fn mail_server(acceptor: Option<TlsAcceptor>, from_the_start: bool) -> (u16, Heard) {
    let (listener, port) = listener().await;
    let heard = Heard::default();
    let kept = Arc::clone(&heard);
    tokio::spawn(async move {
        let (stream, _) = listener.accept().await.expect("a client");
        let Some(acceptor) = acceptor else {
            return drop(talk(stream, true, &kept).await);
        };
        let stream: TcpStream = if from_the_start {
            stream
        } else {
            talk(stream, true, &kept).await.expect("STARTTLS")
        };
        let stream = acceptor.accept(stream).await.expect("a handshake");
        kept.lock().expect("lock").push_str("(encrypted)\n");
        drop(talk(stream, from_the_start, &kept).await);
    });
    (port, heard)
}

/// Serves one session, until `QUIT` or until `STARTTLS`, which gives the stream back.
async fn talk<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    greets: bool,
    heard: &Heard,
) -> Option<S> {
    let mut stream = BufReader::new(stream);
    if greets {
        stream.write_all(b"220 hi\r\n").await.expect("sent");
    }
    let mut in_mail = false;
    loop {
        let mut line = String::new();
        if stream.read_line(&mut line).await.unwrap_or(0) == 0 {
            return None;
        }
        heard.lock().expect("lock").push_str(&line);
        let answer = match line.trim_end() {
            "." => "250 queued\r\n",
            _ if in_mail => continue,
            "DATA" => "354 go on\r\n",
            "RCPT TO:<bad@b.c>" => "550 no such user\r\n",
            "STARTTLS" => "220 go on\r\n",
            line if line.starts_with("EHLO") => "250 AUTH PLAIN\r\n",
            line if line.starts_with("AUTH") => "235 ok\r\n",
            _ => "250 ok\r\n",
        };
        stream.write_all(answer.as_bytes()).await.expect("sent");
        stream.flush().await.expect("sent");
        in_mail = line.trim_end() == "DATA";
        if line.trim_end() == "STARTTLS" {
            return Some(stream.into_inner());
        }
    }
}

fn channels(configs: &Value) -> Channels {
    let entries = configs.as_object().expect("configurations").iter();
    let entries = entries.map(|(id, config)| {
        let mut config = config.clone();
        config["name"] = json!(id);
        (
            id.clone(),
            json!({"created_time_ms": 1, "last_updated_time_ms": 1, "config": config}),
        )
    });
    let entries: serde_json::Map<String, Value> = entries.collect();
    serde_json::from_value(entries.into()).expect("channels")
}

fn webhook(url: &str) -> Value {
    json!({"config_type": "webhook", "webhook": {"url": url, "header_params": {"X-Key": "test-token", "Host": "evil.example"}}})
}

fn message() -> Message {
    Message {
        title: "Disk".to_owned(),
        text: "full".to_owned(),
    }
}

fn status(code: u16, text: &str) -> Status {
    Status::new(code, text)
}

async fn deliver(notifier: &Notifier, configs: &Value, id: &str) -> Delivery {
    notifier.deliver(&channels(configs), id, &message()).await
}

#[tokio::test]
async fn a_webhook_gets_the_message() {
    let (app, heard) = web();
    let (listener, port) = listener().await;
    tokio::spawn(async move { axum::serve(listener, app).await });
    let configs = json!({"hook": webhook(&format!("http://127.0.0.1:{port}/a?b=c"))});
    let delivery = deliver(&Notifier::default(), &configs, "hook").await;
    assert_eq!(delivery.status, status(200, "Created"));
    let heard = heard.lock().expect("lock").clone();
    assert!(heard.starts_with("POST /a?b=c "), "{heard}");
    for part in [
        "full",
        r#""x-key": "test-token""#,
        &format!(r#""host": "127.0.0.1:{port}""#),
    ] {
        assert!(heard.contains(part), "{part} in {heard}");
    }
    assert!(!heard.contains("evil"), "{heard}");
}

#[rstest]
#[case::a_failure("/broken", "Failed: 502 Bad Gateway")]
#[case::a_redirect("/moved", "Failed: 302 Found")]
#[tokio::test]
async fn an_answer_that_is_no_success_is_a_failure(#[case] path: &str, #[case] why: &str) {
    let (app, heard) = web();
    let (listener, port) = listener().await;
    tokio::spawn(async move { axum::serve(listener, app).await });
    let configs = json!({"hook": webhook(&format!("http://127.0.0.1:{port}{path}"))});
    let delivery = deliver(&Notifier::default(), &configs, "hook").await;
    let expected = format!("Failed to send webhook message {why}");
    assert_eq!(delivery.status, status(500, &expected));
    assert_eq!(heard.lock().expect("lock").matches("POST").count(), 1);
}

#[rstest]
#[case::trusted(true)]
#[case::unknown(false)]
#[tokio::test]
async fn a_secret_goes_only_to_a_server_that_is_trusted(#[case] trusted: bool) {
    let certificate = certificate();
    let (app, heard) = web();
    let (listener, port) = listener().await;
    let acceptor = certificate.acceptor.clone();
    let never = std::future::pending();
    tokio::spawn(crate::serve::serve_tls(listener, app, acceptor, never));
    let config = Notifications {
        ca_file: trusted.then(|| certificate.file.clone()),
        ..Notifications::default()
    };
    let notifier = Notifier::new(&config).expect("a notifier");
    let configs = json!({"hook": webhook(&format!("https://localhost:{port}/"))});
    let delivery = deliver(&notifier, &configs, "hook").await;
    assert_eq!(delivery.status.is_success(), trusted, "{delivery:?}");
    assert_eq!(!heard.lock().expect("lock").is_empty(), trusted);
}

#[rstest]
#[case::missing("gone", 404, "Channel gone not found")]
#[case::no_channel("group", 404, "Channel not found")]
#[case::turned_off("off", 423, "The channel is muted")]
#[case::without_an_account("orphan", 404, "the email account gone is not there")]
#[case::account_of_another_type("odd", 404, "the email account group is not there")]
#[case::to_nobody("nobody", 400, "the channel has no recipients")]
#[tokio::test]
async fn a_channel_that_cannot_send_says_why(
    #[case] id: &str,
    #[case] code: u16,
    #[case] why: &str,
) {
    let mail = |account: &str, to: Value| json!({"config_type": "email", "email": {"email_account_id": account, "recipient_list": to}});
    let to = json!([{"recipient": "a@b.c"}]);
    let configs = json!({
        "group": {"config_type": "email_group", "email_group": {"recipient_list": []}},
        "off": {"config_type": "webhook", "is_enabled": false, "webhook": {"url": "http://127.0.0.1:1/"}},
        "orphan": mail("gone", to.clone()),
        "odd": mail("group", to),
        "server": {"config_type": "smtp_account",
            "smtp_account": {"host": "127.0.0.1", "port": 1, "method": "none", "from_address": "a@b.c"}},
        "nobody": mail("server", json!([])),
    });
    let delivery = deliver(&Notifier::default(), &configs, id).await;
    assert_eq!(delivery.status, status(code, why));
}

/// The mail server `port`, and a channel to three addresses, one of them twice.
fn mailing(port: u16, method: &str) -> Value {
    json!({
        "ops": {"config_type": "smtp_account", "smtp_account":
            {"host": "localhost", "port": port, "method": method, "from_address": "edge@b.c"}},
        "team": {"config_type": "email_group", "email_group":
            {"recipient_list": [{"recipient": "ann@b.c"}, {"recipient": "bob@b.c"}]}},
        "mail": {"config_type": "email", "email": {"email_account_id": "ops", "email_group_id_list": ["team"],
            "recipient_list": [{"recipient": "bad@b.c"}, {"recipient": "ann@b.c"}]}},
    })
}

/// The login that the mail server `ops` gets when it is `host`.
fn login_at(host: &str) -> BTreeMap<String, Account> {
    let account = Account {
        host: Some(host.to_owned()),
        username: Some("edge".to_owned()),
        password: Some(Secret("changeme".to_owned())),
        password_file: None,
    };
    [("ops".to_owned(), account)].into()
}

/// Channels come from the API: one could name a server of its writer.
#[tokio::test]
async fn another_server_gets_no_login() {
    let (port, heard) = mail_server(None, false).await;
    let config = Notifications {
        email: login_at("mail.example"),
        ..Notifications::default()
    };
    let notifier = Notifier::new(&config).expect("a notifier");
    let delivery = deliver(&notifier, &mailing(port, "none"), "mail").await;
    let why = "sendEmail Error, status:localhost is not notifications.email.ops.host, so it gets no login";
    assert_eq!(delivery.status, status(503, why));
    assert_eq!(*heard.lock().expect("lock"), "");
}

#[rstest]
#[case::plain("none", "EHLO edgewit\r\nAUTH PLAIN")]
#[case::encrypted("ssl", "(encrypted)\nEHLO edgewit\r\nAUTH PLAIN")]
#[case::encrypted_later(
    "start_tls",
    "EHLO edgewit\r\nSTARTTLS\r\n(encrypted)\nEHLO edgewit\r\nAUTH PLAIN"
)]
#[tokio::test]
async fn every_address_gets_a_mail_of_its_own(#[case] method: &str, #[case] start: &str) {
    let certificate = certificate();
    let acceptor = (method != "none").then(|| certificate.acceptor.clone());
    let (port, heard) = mail_server(acceptor, method == "ssl").await;
    let config = Notifications {
        ca_file: Some(certificate.file.clone()),
        email: login_at("LocalHost"),
        ..Notifications::default()
    };
    let notifier = Notifier::new(&config).expect("a notifier");
    let delivery = deliver(&notifier, &mailing(port, method), "mail").await;

    let refused = status(502, "sendEmail Error, status:550 no such user");
    let expected = [
        ("bad@b.c".to_owned(), refused),
        ("ann@b.c".to_owned(), status(200, "Success")),
        ("bob@b.c".to_owned(), status(200, "Success")),
    ];
    assert_eq!(delivery.mails, expected);
    assert_eq!(delivery.status, status(207, "Errors"));
    let heard = heard.lock().expect("lock").clone();
    assert!(heard.starts_with(start), "{heard}");
    assert_eq!(heard.matches("Subject: Disk\r\n").count(), 2, "{heard}");
    let year = format!("{}", 1970 + now_millis() / 31_556_952_000);
    let date = heard.lines().find(|line| line.starts_with("Date: "));
    let date = date.expect("a date");
    assert!(date.contains(&year) && date.ends_with(" +0000"), "{date}");
}

#[tokio::test]
async fn a_mail_server_that_is_away_fails_every_address() {
    let port = edgewit_testkit_ports::free_port();
    let delivery = deliver(&Notifier::default(), &mailing(port, "none"), "mail").await;
    assert_eq!(delivery.mails.len(), 3);
    let why = &delivery.status;
    let start = format!("sendEmail Error, status:Connect to localhost:{port} failed: ");
    assert!(why.code == 503 && why.text.starts_with(&start), "{why:?}");
}
