use rstest::rstest;
use tokio::io::{AsyncReadExt as _, DuplexStream, duplex};

use super::*;

/// A server that says each of `says` after a line of the client, the first at once, and returns what the client said.
async fn server(stream: DuplexStream, says: &[&str]) -> String {
    let mut stream = BufReader::new(stream);
    let mut heard = String::new();
    let mut in_mail = false;
    for say in says {
        stream
            .get_mut()
            .write_all(say.as_bytes())
            .await
            .expect("sent");
        loop {
            let mut line = String::new();
            if stream.read_line(&mut line).await.expect("read") == 0 {
                return heard;
            }
            heard.push_str(&line);
            in_mail = if in_mail {
                line != ".\r\n"
            } else {
                say.starts_with("354") && line != ".\r\n"
            };
            if !in_mail {
                break;
            }
        }
    }
    drop(stream);
    heard
}

fn login() -> Login {
    Login {
        user: "ann".to_owned(),
        password: "test-password".to_owned(),
    }
}

const CAN: &str = "250-mail.example\r\n250-SIZE 1000\r\n250 AUTH LOGIN PLAIN\r\n";

#[tokio::test]
async fn mails_are_handed_over_one_by_one() {
    let (ours, theirs) = duplex(1024);
    let client = async {
        let mut session = Session::open(ours, false, Some(&login()))
            .await
            .expect("a session");
        let refused = session
            .send("a@b.c", "bad@b.c", "Subject: x\r\n\r\neA==\r\n")
            .await;
        assert_eq!(
            refused.expect_err("refused").to_string(),
            "550 no such user"
        );
        session
            .send("a@b.c", "d@b.c", "Subject: y\r\n\r\neQ==\r\n")
            .await
            .expect("sent");
        session.close().await;
    };
    let says = [
        "220 mail.example\r\n",
        CAN,
        "235 ok\r\n",
        "250 ok\r\n",
        "550 no such user\r\n",
        "250 ok\r\n",
        "250 ok\r\n",
        "251 ok\r\n",
        "354 go on\r\n",
        "250 queued\r\n",
        "221 bye\r\n",
    ];
    let ((), heard) = tokio::join!(client, server(theirs, &says));
    let expected = "EHLO edgewit\r\n\
        AUTH PLAIN AGFubgB0ZXN0LXBhc3N3b3Jk\r\n\
        MAIL FROM:<a@b.c>\r\nRCPT TO:<bad@b.c>\r\nRSET\r\n\
        MAIL FROM:<a@b.c>\r\nRCPT TO:<d@b.c>\r\nDATA\r\nSubject: y\r\n\r\neQ==\r\n.\r\n\
        QUIT\r\n";
    assert_eq!(heard, expected);
}

#[tokio::test]
async fn an_older_server_asks_for_name_and_password() {
    let (ours, theirs) = duplex(1024);
    let client = async {
        let login = login();
        let opened = Session::open(ours, false, Some(&login)).await;
        opened.expect("a session").close().await;
    };
    let says = [
        "220 hi\r\n",
        "250-x\r\n250 auth login\r\n",
        "334 VXNlcg\r\n",
        "334 UGFzcw\r\n",
        "235 ok\r\n",
        "221 bye\r\n",
    ];
    let ((), heard) = tokio::join!(client, server(theirs, &says));
    assert_eq!(
        heard,
        "EHLO edgewit\r\nAUTH LOGIN\r\nYW5u\r\ndGVzdC1wYXNzd29yZA==\r\nQUIT\r\n"
    );
}

#[tokio::test]
async fn the_connection_is_encrypted_when_the_server_agrees() {
    let (ours, theirs) = duplex(1024);
    let client = async {
        let stream = start_tls(ours).await.expect("agreed");
        // The caller encrypts the stream here.
        Session::open(stream, true, None)
            .await
            .expect("a session")
            .close()
            .await;
    };
    let says = [
        "220 hi\r\n",
        "250 STARTTLS\r\n",
        "220 go on\r\n",
        "250 x\r\n",
        "221 bye\r\n",
    ];
    let ((), heard) = tokio::join!(client, server(theirs, &says));
    assert_eq!(
        heard,
        "EHLO edgewit\r\nSTARTTLS\r\nEHLO edgewit\r\nQUIT\r\n"
    );
}

/// CVE-2021-38371 and others: what is sent before the encryption starts must not count after it.
#[rstest]
#[case::too_early(&["220 hi\r\n", "250 STARTTLS\r\n", "220 go on\r\n250 injected\r\n"], "the server answered before the connection was encrypted")]
#[case::refused(&["220 hi\r\n", "250 x\r\n", "502 no\r\n"], "502 no")]
#[case::busy(&["421 later\r\n"], "421 later")]
#[case::another_protocol(&["HTTP/1.1 400\r\n"], "the server does not speak SMTP")]
#[case::short(&["x\r\n"], "the server does not speak SMTP")]
#[tokio::test]
async fn a_server_that_does_not_encrypt_gets_nothing(#[case] says: &[&str], #[case] why: &str) {
    let (ours, theirs) = duplex(1024);
    let client = async { start_tls(ours).await.expect_err("refused").to_string() };
    let (error, _) = tokio::join!(client, server(theirs, says));
    assert_eq!(error, why);
}

#[rstest]
#[case::no_login(&["220 hi\r\n", "250 x\r\n"], "the server takes no password here (AUTH PLAIN or LOGIN)")]
#[case::other_ways(&["220 hi\r\n", "250 AUTH XOAUTH2\r\n"], "the server takes no password here (AUTH PLAIN or LOGIN)")]
#[case::wrong_password(&["220 hi\r\n", CAN, "535-wrong\r\n535 password\r\n"], "535 wrong password")]
#[tokio::test]
async fn a_login_that_is_not_taken_is_an_error(#[case] says: &[&str], #[case] why: &str) {
    let (ours, theirs) = duplex(1024);
    let login = login();
    let client = async {
        Session::open(ours, false, Some(&login))
            .await
            .expect_err("refused")
            .to_string()
    };
    let (error, _) = tokio::join!(client, server(theirs, says));
    assert_eq!(error, why);
}

#[tokio::test]
async fn an_endless_answer_is_not_read_to_the_end() {
    let (ours, mut theirs) = duplex(1024);
    let flood = async {
        while theirs.write_all(&[b'2'; 512]).await.is_ok() {}
        let mut rest = Vec::new();
        let _ = theirs.read_to_end(&mut rest).await;
    };
    let client = async { start_tls(ours).await.expect_err("refused").to_string() };
    let ((), error) = tokio::join!(flood, client);
    assert_eq!(error, "the server's answer is too long");
}

#[tokio::test]
async fn a_server_that_hangs_up_is_an_error() {
    let (ours, theirs) = duplex(1024);
    drop(theirs);
    let error = start_tls(ours).await.expect_err("an error");
    assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
}

#[rstest]
#[case::the_longest(65_536, "")]
#[case::one_more(65_537, "the server's answer is too long")]
#[tokio::test]
async fn an_answer_can_be_long(#[case] length: usize, #[case] why: &str) {
    let (ours, theirs) = duplex(1024);
    let hello = format!("250 {}\r\n", "x".repeat(length - 6));
    let client = async {
        let opened = Session::open(ours, false, None).await;
        opened.map_or_else(|err| err.to_string(), |_| String::new())
    };
    let says = ["220 hi\r\n", hello.as_str()];
    let (error, _) = tokio::join!(client, server(theirs, &says));
    assert_eq!(error, why);
}
