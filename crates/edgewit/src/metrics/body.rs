//! Reading a request's body, compressed or not, no larger than `limits.max_body_bytes` either way.

use std::io::Read;

use axum::{
    body::{Body, Bytes, to_bytes},
    http::{HeaderMap, HeaderValue, StatusCode, header::CONTENT_ENCODING},
};
use flate2::read::MultiGzDecoder;

use super::Refusal;

/// How many bytes of a body are decompressed before they are counted.
const STEP: u64 = 1024 * 1024;

/// How a body is compressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coding {
    Identity,
    Gzip,
    /// Snappy's block format, as Prometheus sends it.
    Snappy,
}

impl Coding {
    /// What `Content-Encoding` says, which must be nothing or `compressed`.
    ///
    /// # Errors
    ///
    /// 415 for any other.
    pub fn of(headers: &HeaderMap, compressed: Self) -> Result<Self, Refusal> {
        let written = headers.get(CONTENT_ENCODING).map(HeaderValue::as_bytes);
        let written = written.unwrap_or_default().trim_ascii();
        if written.is_empty() || written.eq_ignore_ascii_case(b"identity") {
            Ok(Self::Identity)
        } else if written.eq_ignore_ascii_case(compressed.name().as_bytes()) {
            Ok(compressed)
        } else {
            let reason = format!("Content-Encoding must be [{}] or none", compressed.name());
            Err(Refusal::new(StatusCode::UNSUPPORTED_MEDIA_TYPE, reason))
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Identity => "identity",
            Self::Gzip => "gzip",
            Self::Snappy => "snappy",
        }
    }

    /// `body` as it was before it was compressed, if it was at most `max` bytes. `count` takes how many more there are before they
    /// are kept, and may refuse them.
    pub fn decode(
        self,
        body: Bytes,
        max: usize,
        count: impl FnMut(usize) -> Result<(), Refusal>,
    ) -> Result<Bytes, Refusal> {
        match self {
            Self::Identity => Ok(body),
            Self::Gzip => gunzip(&body, max, count),
            Self::Snappy => unsnap(&body, max, count),
        }
    }
}

/// Reads `body`, which `limits.max_body_bytes` already limits.
pub async fn read(body: Body) -> Result<Bytes, Refusal> {
    to_bytes(body, usize::MAX).await.map_err(|err| {
        if crate::limits::is_too_large(&err) {
            too_large()
        } else {
            Refusal::from(err.to_string())
        }
    })
}

pub fn too_large() -> Refusal {
    Refusal::new(
        StatusCode::PAYLOAD_TOO_LARGE,
        "the metrics take more than limits.max_body_bytes",
    )
}

fn gunzip(
    body: &[u8],
    max: usize,
    mut count: impl FnMut(usize) -> Result<(), Refusal>,
) -> Result<Bytes, Refusal> {
    let mut reader = MultiGzDecoder::new(body);
    let mut plain = Vec::new();
    loop {
        let read = reader
            .by_ref()
            .take(STEP)
            .read_to_end(&mut plain)
            .map_err(|err| Refusal::from(format!("the body is not gzip: {err}")))?;
        if plain.len() > max {
            return Err(too_large());
        }
        if read == 0 {
            return Ok(plain.into());
        }
        count(read)?;
    }
}

fn unsnap(
    body: &[u8],
    max: usize,
    mut count: impl FnMut(usize) -> Result<(), Refusal>,
) -> Result<Bytes, Refusal> {
    let not_snappy = |err| Refusal::from(format!("the body is not snappy: {err}"));
    // The body says how large it was, so a small one cannot make a large one.
    let length = snap::raw::decompress_len(body).map_err(not_snappy)?;
    if length > max {
        return Err(too_large());
    }
    count(length)?;
    let plain = snap::raw::Decoder::new().decompress_vec(body);
    Ok(plain.map_err(not_snappy)?.into())
}

#[cfg(test)]
mod tests;
