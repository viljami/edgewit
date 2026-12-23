//! Durable whole-file replacement (ADR 0005): write `<name>.tmp`, fsync it, rename it over `<name>`, fsync the
//! directory. Under an unlocked `data_dir` the files are sealed (`crate::vault`), so they are read here too. A crash leaves the old or the new file, and the rename is durable only once the directory is synced.

use std::{
    fs::{self, File},
    io::{self, Write},
    path::Path,
};

use crate::{sm::random_suffix, vault};

/// Replaces `dir/name` with `bytes` atomically and durably, sealed when `dir` is.
///
/// # Errors
///
/// Any I/O failure; the old file is then still whole.
pub fn write(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    match vault::of(&dir.join(name)) {
        Some(vault) => write_plain(dir, name, &vault.seal(bytes)?),
        None => write_plain(dir, name, bytes),
    }
}

/// The content of the file at `path` that [`write`] wrote.
///
/// # Errors
///
/// Any I/O failure, or a sealed file that cannot be opened.
pub fn read(path: &Path) -> io::Result<Vec<u8>> {
    let bytes = fs::read(path)?;
    vault::content(vault::of(path).as_deref(), bytes)
        .map_err(|err| io::Error::new(err.kind(), format!("{}: {err}", path.display())))
}

/// [`read`], as text.
///
/// # Errors
///
/// Those of [`read`], or the content is not UTF-8.
pub fn read_to_string(path: &Path) -> io::Result<String> {
    String::from_utf8(read(path)?).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

/// [`write`] of `bytes` as they are, for a file that is read before the vault is open or that seals its own content.
///
/// # Errors
///
/// Any I/O failure; the old file is then still whole.
pub fn write_plain(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    replace(dir, &format!("{name}.tmp"), name, bytes)
}

/// [`write_plain`], for a file that other processes may write at the same time, such as the nodes of a cluster in a
/// directory they share. The last one wins; a temporary file that they shared would fail the others, or mix them.
///
/// # Errors
///
/// Any I/O failure; the old file is then still whole.
pub fn write_shared(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let tmp = format!("{name}.{}.tmp", random_suffix()?);
    // Nobody would write over it, unlike the one of `write_plain`.
    replace(dir, &tmp, name, bytes).inspect_err(|_| drop(fs::remove_file(dir.join(&tmp))))
}

fn replace(dir: &Path, tmp: &str, name: &str, bytes: &[u8]) -> io::Result<()> {
    let tmp = dir.join(tmp);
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

#[cfg(test)]
mod tests;
