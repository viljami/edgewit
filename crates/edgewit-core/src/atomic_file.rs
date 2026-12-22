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
    sync_dir(dir)
}

/// Makes the names in `dir` durable: a file or directory made, renamed or removed there.
///
/// # Errors
///
/// `dir` cannot be opened or synced.
pub fn sync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

/// Creates `dir` and its missing parents durably: syncing a file in a new directory keeps the file, not the
/// directory's own name in its parent.
///
/// # Errors
///
/// Any I/O failure.
pub fn create_dir_all(dir: &Path) -> io::Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    let parent = dir.parent().filter(|parent| !parent.as_os_str().is_empty());
    if let Some(parent) = parent {
        create_dir_all(parent)?;
    }
    match fs::create_dir(dir) {
        // Another thread made it.
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists && dir.is_dir() => {}
        made => made?,
    }
    parent.map_or(Ok(()), sync_dir)
}
