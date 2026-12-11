use std::sync::Arc;

use edgewit_core::{catalog::Catalog, engine::Engine};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

use super::serve;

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
