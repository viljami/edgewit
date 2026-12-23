use std::io::Write;

use axum::{
    body::Bytes,
    http::{HeaderMap, StatusCode, header::CONTENT_ENCODING},
};
use flate2::{Compression, write::GzEncoder};
use rstest::rstest;

use super::Coding;

fn gzip(plain: &[u8]) -> Bytes {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(plain).unwrap();
    encoder.finish().unwrap().into()
}

#[rstest]
#[case::none(None, Coding::Identity)]
#[case::identity(Some("identity"), Coding::Identity)]
#[case::gzip(Some(" GZIP"), Coding::Gzip)]
#[case::other(Some("zstd"), Coding::Unknown)]
fn the_header_says_how_a_body_is_compressed(
    #[case] header: Option<&'static str>,
    #[case] coding: Coding,
) {
    let mut headers = HeaderMap::new();
    if let Some(header) = header {
        headers.insert(CONTENT_ENCODING, header.parse().unwrap());
    }
    assert_eq!(Coding::of(&headers), coding);
}

#[test]
fn a_body_that_grows_past_the_limit_is_refused() {
    let small = gzip(&[0; 1000]);
    assert_eq!(
        Coding::Gzip.decode(small.clone(), 1000).unwrap().len(),
        1000
    );
    let refused = Coding::Gzip.decode(small, 999).unwrap_err();
    assert_eq!(refused.status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[test]
fn a_body_that_is_not_as_it_says_is_refused() {
    let refused = Coding::Gzip
        .decode(Bytes::from_static(b"load 1"), 99)
        .unwrap_err();
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
    let refused = Coding::Unknown.decode(Bytes::new(), 99).unwrap_err();
    assert_eq!(refused.status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
}
