//! Reading a request's body, compressed or not, no larger than `limits.max_body_bytes` either way.

use std::io::Read;

use axum::{
    body::{Body, Bytes, to_bytes},
    http::{HeaderMap, StatusCode, header::CONTENT_ENCODING},
};
use flate2::read::MultiGzDecoder;

use super::Refusal;

/// How a body is compressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coding {
    Identity,
    Gzip,
    /// One Edgewit does not read.
    Unknown,
}

impl Coding {
    /// What `Content-Encoding` says.
    pub fn of(headers: &HeaderMap) -> Self {
        let Some(coding) = headers.get(CONTENT_ENCODING) else {
            return Self::Identity;
        };
        match coding
            .as_bytes()
            .trim_ascii()
            .to_ascii_lowercase()
            .as_slice()
        {
            b"" | b"identity" => Self::Identity,
            b"gzip" => Self::Gzip,
            _ => Self::Unknown,
        }
    }

    /// `body` as it was before it was compressed, if it was at most `max` bytes.
    pub fn decode(self, body: Bytes, max: usize) -> Result<Bytes, Refusal> {
        match self {
            Self::Identity => Ok(body),
            Self::Gzip => gunzip(&body, max),
            Self::Unknown => Err(Refusal::new(
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "Content-Encoding must be [gzip] or none",
            )),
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

fn gunzip(body: &[u8], max: usize) -> Result<Bytes, Refusal> {
    let limit = u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1);
    let mut plain = Vec::new();
    MultiGzDecoder::new(body)
        .take(limit)
        .read_to_end(&mut plain)
        .map_err(|err| Refusal::from(format!("the body is not gzip: {err}")))?;
    if plain.len() > max {
        return Err(too_large());
    }
    Ok(plain.into())
}

#[cfg(test)]
mod tests;
