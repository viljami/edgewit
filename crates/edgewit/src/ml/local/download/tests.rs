//! Where archives come from.

use axum::{
    Router,
    http::StatusCode,
    response::{IntoResponse as _, Redirect},
    routing::get,
};
use rstest::rstest;
use tempfile::TempDir;

use super::*;

/// The SHA-256 of `abc`.
const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

fn address() -> Address {
    Address {
        trusted: Some("^(http|file)://[^!]*$".to_owned()),
        is_private: true,
        path: None,
    }
}

/// Fetches `path` of a server that has `abc` at `/abc`, at most `most` bytes.
async fn fetched(
    address: &Address,
    path: &str,
    most: u64,
) -> Result<(String, u64, String), String> {
    let server = Router::new()
        .route("/abc", get(|| async { "abc" }))
        .route("/moved", get(|| async { Redirect::temporary("/abc") }))
        .route(
            "/untrusted",
            get(|| async { Redirect::temporary("/abc?!") }),
        )
        .route("/circle", get(|| async { Redirect::temporary("/circle") }))
        .route(
            "/nowhere",
            get(|| async { StatusCode::FOUND.into_response() }),
        )
        .route(
            "/elsewhere",
            get(|| async { Redirect::temporary("file://localhost/etc/passwd") }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move { axum::serve(listener, server).await });
    let dir = TempDir::new().unwrap();
    let to = dir.path().join("to");
    let url = format!("http://127.0.0.1:{port}{path}");
    let fetched = Ml::default().fetch(address, &url, &to, most).await;
    server.abort();
    let (size, hash) =
        fetched.map_err(|refused| refused.reason.replace(&port.to_string(), "PORT"))?;
    Ok((std::fs::read_to_string(to).unwrap(), size, hash))
}

#[rstest]
#[case::at_once("/abc")]
#[case::moved("/moved")]
#[tokio::test]
async fn an_archive_is_written_with_its_size_and_hash(#[case] path: &str) {
    let expected = ("abc".to_owned(), 3, ABC.to_owned());
    assert_eq!(fetched(&address(), path, 3).await, Ok(expected));
}

#[rstest]
#[case::too_large("/abc", 2, "The model cannot be fetched: it has more than 2 bytes")]
#[case::missing(
    "/x",
    9,
    "The model cannot be fetched: http://127.0.0.1:PORT/x answered 404 Not Found"
)]
#[case::in_a_circle(
    "/circle",
    9,
    "The model cannot be fetched: its address leads to too many others"
)]
#[case::untrusted("/untrusted", 9, "URL can't match trusted url regex")]
#[case::nowhere("/nowhere", 9, "The model cannot be fetched: empty string")]
#[case::to_a_file(
    "/elsewhere",
    9,
    "The model cannot be fetched: its address has to be [https], [http] or [file]"
)]
#[tokio::test]
async fn other_answers_are_refused(#[case] path: &str, #[case] most: u64, #[case] reason: &str) {
    assert_eq!(
        fetched(&address(), path, most).await,
        Err(reason.to_owned())
    );
}

#[tokio::test]
async fn a_private_address_has_to_be_allowed() {
    let address = Address {
        is_private: false,
        ..address()
    };
    let refused = fetched(&address, "/abc", 9).await.unwrap_err();
    let reason = "The model cannot be fetched: 127.0.0.1 has a private address: see \
                  [plugins.ml_commons.connector.private_ip_enabled]";
    assert_eq!(refused, reason);
}

#[rstest]
#[case::fits(Some("^file://"), true)]
#[case::other(Some("^https://"), false)]
#[case::damaged(Some("("), false)]
#[case::without_one(None, true)]
fn an_address_has_to_be_trusted(#[case] trusted: Option<&str>, #[case] is_trusted: bool) {
    let address = Address {
        trusted: trusted.map(str::to_owned),
        ..address()
    };
    assert_eq!(address.check("file:///m.zip").is_ok(), is_trusted);
}

#[tokio::test]
async fn a_file_is_read_in_its_directory_only() {
    let dir = TempDir::new().unwrap();
    let models = dir.path().join("models");
    std::fs::create_dir(&models).unwrap();
    std::fs::write(models.join("m.zip"), "abc").unwrap();
    std::fs::write(dir.path().join("secret"), "abc").unwrap();
    std::os::unix::fs::symlink(dir.path().join("secret"), models.join("link")).unwrap();
    let to = dir.path().join("to");
    let from = async |path: Option<&Path>, name: &str| {
        let address = Address {
            path: path.map(Path::to_owned),
            ..address()
        };
        let url = format!("file://{}/{name}", models.display());
        let fetched = Ml::default().fetch(&address, &url, &to, 9).await;
        fetched.map_err(|refused| refused.reason)
    };
    assert_eq!(from(Some(&models), "m.zip").await, Ok((3, ABC.to_owned())));
    assert_eq!(std::fs::read_to_string(&to).unwrap(), "abc");
    for name in ["../secret", "link", "gone"] {
        let refused = from(Some(&models), name).await.unwrap_err();
        assert!(refused.ends_with(" in [ml.model_path]"), "{refused}");
    }
    let refused = from(None, "m.zip").await.unwrap_err();
    assert!(
        refused.contains("[ml.model_path] names the directory"),
        "{refused}"
    );
}
