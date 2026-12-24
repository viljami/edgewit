use std::io::Write;

use axum::{
    body::Bytes,
    http::{HeaderMap, StatusCode, header::CONTENT_ENCODING},
};
use flate2::{Compression, write::GzEncoder};
use rstest::rstest;

use super::Coding;
use crate::metrics::Refusal;

fn gzip(plain: &[u8]) -> Bytes {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(plain).unwrap();
    encoder.finish().unwrap().into()
}

fn snappy(plain: &[u8]) -> Bytes {
    snap::raw::Encoder::new()
        .compress_vec(plain)
        .unwrap()
        .into()
}

#[rstest]
#[case::none(None, Some(Coding::Identity))]
#[case::identity(Some("identity"), Some(Coding::Identity))]
#[case::gzip(Some(" GZIP"), Some(Coding::Gzip))]
#[case::not_here(Some("snappy"), None)]
fn the_header_says_how_a_body_is_compressed(
    #[case] header: Option<&'static str>,
    #[case] coding: Option<Coding>,
) {
    let mut headers = HeaderMap::new();
    if let Some(header) = header {
        headers.insert(CONTENT_ENCODING, header.parse().unwrap());
    }
    let found = Coding::of(&headers, Coding::Gzip);
    let refused = Refusal::new(
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
        "Content-Encoding must be [gzip] or none",
    );
    assert_eq!(found, coding.ok_or(refused));
}

#[rstest]
#[case::gzip(Coding::Gzip, gzip(&[0; 1000]))]
#[case::snappy(Coding::Snappy, snappy(&[0; 1000]))]
fn a_body_that_grows_past_the_limit_is_refused(#[case] coding: Coding, #[case] small: Bytes) {
    assert_eq!(
        coding.decode(small.clone(), 1000, |_| Ok(())).unwrap(),
        [0; 1000][..]
    );
    let refused = coding.decode(small, 999, |_| Ok(())).unwrap_err();
    assert_eq!(refused.status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[rstest]
#[case::gzip(Coding::Gzip)]
#[case::snappy(Coding::Snappy)]
fn a_body_that_is_not_as_it_says_is_refused(#[case] coding: Coding) {
    let refused = coding
        .decode(Bytes::from_static(b"\x05load"), 99, |_| Ok(()))
        .unwrap_err();
    assert_eq!(refused.status, StatusCode::BAD_REQUEST);
}

#[rstest]
#[case::gzip(Coding::Gzip, gzip(&vec![0; 3 << 20]))]
#[case::snappy(Coding::Snappy, snappy(&vec![0; 3 << 20]))]
fn a_body_counts_as_it_grows(#[case] coding: Coding, #[case] small: Bytes) {
    let mut counted = 0;
    let plain = coding.decode(small.clone(), 4 << 20, |more| {
        counted += more;
        Ok(())
    });
    assert_eq!(plain.unwrap().len(), counted);
    let mut asked = 0;
    let refused = coding.decode(small, 4 << 20, |_| {
        asked += 1;
        Err(Refusal::new(StatusCode::TOO_MANY_REQUESTS, "full"))
    });
    assert_eq!(refused.unwrap_err().reason, "full");
    assert_eq!(asked, 1, "it went on after the refusal");
}
