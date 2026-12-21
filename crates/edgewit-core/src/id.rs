//! Document ids (ADR 0006, ADR 0082): checking a client's id, generating one when the client gives none, and random
//! ids for uuids.

use std::{
    io,
    sync::{
        OnceLock,
        atomic::{AtomicU32, Ordering},
    },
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

/// A new random id: 20 characters of URL-safe base64 from 6 bytes of the time in milliseconds and 9 random bytes.
/// For names that must not be guessed or shared, such as cluster, node and snapshot uuids.
///
/// # Errors
///
/// When the system has no randomness or its clock is before 1970.
pub fn generate() -> io::Result<String> {
    let mut bytes = [0_u8; 15];
    bytes[..6].copy_from_slice(&millis()?);
    getrandom::fill(&mut bytes[6..]).map_err(io::Error::other)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// A new document id, for a document indexed without one (ADR 0082): 20 characters of URL-safe base64 from 6 bytes
/// of the time in milliseconds, 5 random bytes drawn once per process and a 4-byte counter. Ids from one node sort
/// (as bytes) by time and then by the order they were made, and neighbours share most of their bytes, so the index stores them
/// in a few bytes each, as OpenSearch's time-based ids are.
///
/// # Errors
///
/// When the system has no randomness or its clock is before 1970.
pub fn document() -> io::Result<String> {
    static PROCESS: OnceLock<[u8; 5]> = OnceLock::new();
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let process = if let Some(process) = PROCESS.get() {
        process
    } else {
        let mut drawn = [0_u8; 5];
        getrandom::fill(&mut drawn).map_err(io::Error::other)?;
        PROCESS.get_or_init(|| drawn)
    };
    let mut bytes = [0_u8; 15];
    bytes[..6].copy_from_slice(&millis()?);
    bytes[6..11].copy_from_slice(process);
    bytes[11..].copy_from_slice(&COUNTER.fetch_add(1, Ordering::Relaxed).to_be_bytes());
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

/// The time in milliseconds since 1970, as its 6 low big-endian bytes.
fn millis() -> io::Result<[u8; 6]> {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_millis();
    let mut bytes = [0_u8; 6];
    bytes.copy_from_slice(&millis.to_be_bytes()[10..]);
    Ok(bytes)
}

#[cfg(test)]
mod tests;
