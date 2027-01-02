use std::{sync::Arc, time::Duration};

use bytes::Bytes;
use hyper::{HeaderMap, Method};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

use super::Traffic;
use crate::client::{Client, Error};

async fn say(client: &Client, addr: &str) -> Result<Bytes, Error> {
    let headers = HeaderMap::new();
    let sent = client.send(
        addr,
        Method::POST,
        "/",
        &headers,
        Bytes::from_static(b"hello"),
        Duration::from_secs(5),
    );
    sent.await.map(|reply| reply.body)
}

#[tokio::test]
async fn what_is_said_and_heard_is_counted() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buffer = [0; 1024];
        for _ in 0..2 {
            let mut size = stream.read(&mut buffer).await.unwrap();
            while !buffer[..size].ends_with(b"hello") {
                size += stream.read(&mut buffer[size..]).await.unwrap();
            }
            let answer = b"HTTP/1.1 200 OK\r\ncontent-length: 3\r\n\r\nyes";
            stream.write_all(answer).await.unwrap();
        }
    });
    let traffic = Arc::<Traffic>::default();
    let client = Client::counted(None, None, Arc::clone(&traffic));
    assert_eq!(traffic.opened(), 0);

    for _ in 0..2 {
        assert_eq!(say(&client, &addr).await.unwrap(), "yes");
    }

    assert_eq!(traffic.sent(), (2, 10));
    assert_eq!(traffic.received(), (2, 6));
    assert_eq!(traffic.opened(), 1);
}

#[tokio::test]
async fn nothing_is_said_to_a_node_that_is_away() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    drop(listener);
    let traffic = Arc::<Traffic>::default();
    let client = Client::counted(None, None, Arc::clone(&traffic));

    assert!(say(&client, &addr).await.unwrap_err().unreachable);

    assert_eq!(traffic.sent(), (0, 0));
    assert_eq!(traffic.received(), (0, 0));
    assert_eq!(traffic.opened(), 1);
}
