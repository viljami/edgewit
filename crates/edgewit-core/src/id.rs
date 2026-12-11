//! Document ids (ADR 0006): checking a client's id and generating one when the client gives none.

use std::{
    io,
    time::{SystemTime, UNIX_EPOCH},
};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};

use crate::error::IndexError;

/// OpenSearch's limit on an id, in bytes.
pub const MAX_ID_BYTES: usize = 512;

/// Checks a client's id.
///
/// # Errors
///
/// OpenSearch's `action_request_validation_exception` for an id over 512 bytes.
pub fn check(id: &str) -> Result<(), IndexError> {
    if id.len() > MAX_ID_BYTES {
        return Err(IndexError::validation(&format!(
            "id [{id}] is too long, must be no longer than {MAX_ID_BYTES} bytes but was: {}",
            id.len()
        )));
    }
    Ok(())
}

/// A new id: 20 characters of URL-safe base64 from 6 bytes of the time in milliseconds and 9 random bytes, so ids
/// from one node sort roughly by time, like OpenSearch's.
///
/// # Errors
///
/// When the system has no randomness or its clock is before 1970.
pub fn generate() -> io::Result<String> {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_millis();
    let mut bytes = [0_u8; 15];
    bytes[..6].copy_from_slice(&millis.to_be_bytes()[10..]);
    getrandom::fill(&mut bytes[6..]).map_err(io::Error::other)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

#[cfg(test)]
mod tests;
