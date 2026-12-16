//! Durable whole-file replacement (ADR 0005): write `<name>.tmp`, fsync it, rename it over `<name>`, fsync the
//! directory. A crash leaves the old or the new file, and the rename is durable only once the directory is synced.

use std::{
    fs::{self, File},
    io::{self, Write},
    path::Path,
};

/// Replaces `dir/name` with `bytes` atomically and durably.
///
/// # Errors
///
/// Any I/O failure; the old file is then still whole.
pub fn write(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let tmp = dir.join(format!("{name}.tmp"));
    let mut out = File::create(&tmp)?;
    out.write_all(bytes)?;
    out.sync_all()?;
    fs::rename(&tmp, dir.join(name))?;
    File::open(dir)?.sync_all()
}
