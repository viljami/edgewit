//! Raw HTTP/1.1 over a TCP socket, for tests that must send bytes an HTTP client would rewrite or must see bytes a
//! client would drop. Every exchange is bounded: it panics, naming the request line, after [`TIMEOUT`].

use std::time::Duration;

use edgewit_e2e::base_url;
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
    time::timeout,
};

/// The bound on one exchange: connect, write and read one response.
pub const TIMEOUT: Duration = Duration::from_secs(10);

/// One response: status code, header names lowercased with trimmed values, and the body without its framing.
pub struct RawResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl RawResponse {
    /// The first value of the header `name` (lowercase).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    pub fn assert_json_content_type(&self) {
        let content_type = self.header("content-type").unwrap_or_default();
        assert!(
            content_type.starts_with("application/json"),
            "Content-Type was {content_type:?}"
        );
    }
}

/// Host and port of `EDGEWIT_URL`, e.g. `localhost:9200`.
pub fn authority() -> String {
    let url = base_url();
    let rest = url.split_once("://").map_or(url.as_str(), |(_, rest)| rest);
    rest.split('/').next().unwrap().to_owned()
}

/// Sends `request_line` to the server under test byte for byte, with `Host` and `Connection: close`, and reads the
/// response. See [`send_raw_to`].
pub async fn send_raw(request_line: &str) -> RawResponse {
    send_raw_to(&authority(), request_line).await
}

/// Sends `request_line` to `address` byte for byte, with `Host` and `Connection: close`, and reads the response.
/// For HEAD, it then reads on to the close, so body bytes the server wrongly sends show up in `body`.
///
/// # Panics
///
/// When the exchange takes longer than [`TIMEOUT`], or the response is malformed.
pub async fn send_raw_to(address: &str, request_line: &str) -> RawResponse {
    bounded(request_line, async {
        let stream = TcpStream::connect(address).await.unwrap();
        let mut reader = BufReader::new(stream);
        let request = format!("{request_line}\r\nHost: {address}\r\nConnection: close\r\n\r\n");
        let mut response = write_and_read(&mut reader, request_line, &request).await;
        if is_head(request_line) {
            reader.read_to_end(&mut response.body).await.unwrap();
        }
        response
    })
    .await
}

/// Writes `request` (whose first line is `request_line`) on a kept-alive connection and reads one response, so the
/// next call can use the same connection.
///
/// # Panics
///
/// When the exchange takes longer than [`TIMEOUT`], or the response is malformed.
pub async fn exchange(reader: &mut BufReader<TcpStream>, request: &str) -> RawResponse {
    let request_line = request.lines().next().unwrap_or_default().to_owned();
    bounded(
        &request_line,
        write_and_read(reader, &request_line, request),
    )
    .await
}

async fn bounded<T>(request_line: &str, exchange: impl Future<Output = T>) -> T {
    timeout(TIMEOUT, exchange)
        .await
        .unwrap_or_else(|_| panic!("{request_line}: timed out after {TIMEOUT:?}"))
}

async fn write_and_read(
    reader: &mut BufReader<TcpStream>,
    request_line: &str,
    request: &str,
) -> RawResponse {
    reader
        .get_mut()
        .write_all(request.as_bytes())
        .await
        .unwrap();
    read_response(reader, is_head(request_line)).await
}

fn is_head(request_line: &str) -> bool {
    request_line.starts_with("HEAD ")
}

/// Reads exactly one response. The body is framed, in HTTP/1.1 order, by `Transfer-Encoding: chunked`, else
/// `Content-Length`, else the end of the stream; a response to HEAD has none.
///
/// # Panics
///
/// On a malformed status line, header or chunk size. Not bounded by itself: callers go through [`bounded`].
pub async fn read_response(reader: &mut (impl AsyncBufRead + Unpin), head: bool) -> RawResponse {
    let status_line = read_line(reader).await;
    let status = status_line
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("bad status line {status_line:?}"));
    let mut headers = Vec::new();
    loop {
        let line = read_line(reader).await;
        if line.is_empty() {
            break;
        }
        let (name, value) = line
            .split_once(':')
            .unwrap_or_else(|| panic!("bad header line {line:?}"));
        headers.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
    }
    let mut response = RawResponse {
        status,
        headers,
        body: Vec::new(),
    };
    if head {
        return response;
    }
    if response
        .header("transfer-encoding")
        .is_some_and(|value| value.eq_ignore_ascii_case("chunked"))
    {
        response.body = read_chunked(reader).await;
    } else if let Some(length) = response.header("content-length") {
        let length: usize = length
            .parse()
            .unwrap_or_else(|_| panic!("bad Content-Length {length:?}"));
        response.body = vec![0; length];
        reader.read_exact(&mut response.body).await.unwrap();
    } else {
        reader.read_to_end(&mut response.body).await.unwrap();
    }
    response
}

/// A chunked body without its framing: chunk sizes (extensions ignored) up to the 0-size chunk and its CRLF.
async fn read_chunked(reader: &mut (impl AsyncBufRead + Unpin)) -> Vec<u8> {
    let mut body = Vec::new();
    loop {
        let size_line = read_line(reader).await;
        let size_hex = size_line.split(';').next().unwrap_or_default().trim();
        let size = usize::from_str_radix(size_hex, 16)
            .unwrap_or_else(|_| panic!("bad chunk size line {size_line:?}"));
        if size == 0 {
            read_line(reader).await;
            return body;
        }
        let start = body.len();
        body.resize(start + size, 0);
        reader.read_exact(&mut body[start..]).await.unwrap();
        read_line(reader).await;
    }
}

/// One line without its CRLF.
async fn read_line(reader: &mut (impl AsyncBufRead + Unpin)) -> String {
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    line.trim_end_matches(['\r', '\n']).to_owned()
}
