use std::sync::Arc;

use edgewit_core::{catalog::Catalog, engine::Engine};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

use super::serve;

mod clients;

#[tokio::test]
async fn serve_answers_http1_requests_on_the_listener() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let data_dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(data_dir.path()).unwrap();
    tokio::spawn(serve(
        listener,
        crate::app(Arc::new(Engine::new(
            Arc::new(catalog),
            data_dir.path(),
            15 << 20,
        ))),
        std::future::pending(),
    ));

    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();

    assert!(
        response.starts_with("HTTP/1.1 200 OK\r\n"),
        "response: {response}"
    );
    assert!(
        response.contains("\"distribution\":\"opensearch\""),
        "response: {response}"
    );
}

#[tokio::test]
async fn serve_tls_answers_https_and_offers_h2() {
    use rustls::{ClientConfig, RootCertStore, pki_types::ServerName};
    use tokio_rustls::TlsConnector;

    let dir = tempfile::tempdir().unwrap();
    let certified = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let (cert, key) = (dir.path().join("cert.pem"), dir.path().join("key.pem"));
    std::fs::write(&cert, certified.cert.pem()).unwrap();
    std::fs::write(&key, certified.signing_key.serialize_pem()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let catalog = Catalog::open(dir.path()).unwrap();
    let engine = Engine::new(Arc::new(catalog), dir.path(), 15 << 20);
    tokio::spawn(super::serve_tls(
        listener,
        crate::app(Arc::new(engine)),
        crate::tls::acceptor(&cert, &key).unwrap(),
        std::future::pending(),
    ));

    let mut roots = RootCertStore::empty();
    roots.add(certified.cert.der().clone()).unwrap();
    let connect = |alpn: &[u8]| {
        let mut config = ClientConfig::builder_with_provider(crate::tls::provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots.clone())
            .with_no_client_auth();
        config.alpn_protocols = vec![alpn.to_vec()];
        TlsConnector::from(Arc::new(config))
    };
    let name = ServerName::try_from("localhost").unwrap();

    let tcp = TcpStream::connect(addr).await.unwrap();
    let mut stream = connect(b"http/1.1")
        .connect(name.clone(), tcp)
        .await
        .unwrap();
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut response = Vec::new();
    // A TLS peer may close without close_notify after `Connection: close`; what was read counts.
    let _ = stream.read_to_end(&mut response).await;
    let response = String::from_utf8_lossy(&response);
    assert!(
        response.starts_with("HTTP/1.1 200 OK\r\n"),
        "response: {response}"
    );

    let tcp = TcpStream::connect(addr).await.unwrap();
    let stream = connect(b"h2").connect(name, tcp).await.unwrap();
    assert_eq!(stream.get_ref().1.alpn_protocol(), Some(&b"h2"[..]));

    let plain = TcpStream::connect(addr).await.unwrap();
    let mut plain = plain;
    plain
        .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .await
        .unwrap();
    let mut answer = Vec::new();
    let _ = plain.read_to_end(&mut answer).await;
    assert!(
        !String::from_utf8_lossy(&answer).contains("200 OK"),
        "plain HTTP is not served on a TLS listener"
    );
}

/// Sends a `GET /` on `stream` and reads the status line of the answer, or `None` when none comes within `wait`.
async fn status_line(stream: &mut TcpStream, wait: std::time::Duration) -> Option<String> {
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .await
        .unwrap();
    let mut buffer = [0_u8; 64];
    let read = tokio::time::timeout(wait, stream.read(&mut buffer))
        .await
        .ok()?
        .unwrap();
    let text = String::from_utf8_lossy(&buffer[..read]).into_owned();
    text.lines().next().map(str::to_owned)
}

#[tokio::test]
async fn a_connection_past_max_connections_waits_until_one_closes() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = axum::Router::new().route("/", axum::routing::get(|| async { "ok" }));
    let connections = super::Connections {
        max_concurrent_streams: 100,
        max_connections: 1,
        counted: super::Counted::Nodes,
    };
    tokio::spawn(super::serve_limited(
        listener,
        app,
        None,
        connections,
        std::future::pending(),
    ));
    let wait = std::time::Duration::from_millis(300);

    let mut first = TcpStream::connect(addr).await.unwrap();
    assert_eq!(
        status_line(&mut first, wait).await.as_deref(),
        Some("HTTP/1.1 200 OK")
    );
    assert!(super::open_to_nodes() >= 1);
    let mut second = TcpStream::connect(addr).await.unwrap();
    assert_eq!(status_line(&mut second, wait).await, None);

    drop(first);
    let mut buffer = [0_u8; 64];
    let read = tokio::time::timeout(std::time::Duration::from_secs(5), second.read(&mut buffer))
        .await
        .expect("the waiting connection is served once the first closes")
        .unwrap();
    assert!(
        String::from_utf8_lossy(&buffer[..read]).starts_with("HTTP/1.1 200 OK\r\n"),
        "{}",
        String::from_utf8_lossy(&buffer[..read])
    );
}
