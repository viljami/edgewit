//! The channels, kept in `<data_dir>/_notifications/channels.json` (ADR 0194), replaced atomically on every change and
//! published to the cluster. Their addresses are secrets, so only this process's user may read the directory.

use std::{io, path::Path};

use edgewit_core::atomic_file;
use edgewit_notifications::channels::Channels;

/// The file, below `data_dir`.
pub const FILE: &str = "_notifications/channels.json";

/// The stored channels; none without a file.
///
/// # Errors
///
/// The file cannot be read, or holds something else.
pub fn load(data_dir: &Path) -> io::Result<Channels> {
    match atomic_file::read(&data_dir.join(FILE)) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|err| io::Error::other(format!("{FILE} is damaged: {err}"))),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Channels::default()),
        Err(err) => Err(err),
    }
}

/// Stores `channels`.
///
/// # Errors
///
/// Any I/O failure.
pub fn save(data_dir: &Path, channels: &Channels) -> io::Result<()> {
    let bytes = serde_json::to_vec(channels).map_err(io::Error::other)?;
    let (dir, file) = FILE.split_once('/').unwrap_or(("", FILE));
    crate::security::store::write_private(&data_dir.join(dir), file, &bytes)
}

#[cfg(test)]
mod tests;
