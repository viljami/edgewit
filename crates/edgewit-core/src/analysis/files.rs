//! The files that analyzers read: dictionaries and lists of words, below one folder, as those below OpenSearch's `config`.

use std::{
    fmt::Display,
    fs,
    path::{self, Component, Path, PathBuf},
    sync::{PoisonError, RwLock},
};

use crate::error::{ErrorKind, IndexError};

/// The folder in the data directory that has the files, unless `path.analysis` says another.
pub const DIR: &str = "analysis";

static FOLDER: RwLock<Option<PathBuf>> = RwLock::new(None);

/// Reads files below `folder` from now on.
pub fn read_from(folder: &Path) {
    let mut place = FOLDER.write().unwrap_or_else(PoisonError::into_inner);
    *place = Some(folder.to_owned());
}

/// The folder that has the files.
#[must_use]
pub fn folder() -> PathBuf {
    let place = FOLDER.read().unwrap_or_else(PoisonError::into_inner);
    place.clone().unwrap_or_else(|| PathBuf::from(DIR))
}

/// Where the file `value` of a setting is.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for one outside the folder.
pub fn path(value: &str) -> Result<PathBuf, IndexError> {
    below(&folder(), value).ok_or_else(|| {
        IndexError::illegal_argument(format!(
            "Resource path must be inside config directory: {value}"
        ))
    })
}

/// The file that the setting `name` has as its `value`.
///
/// # Errors
///
/// Those of [`path`], and OpenSearch's `illegal_argument_exception` for one that cannot be read.
pub fn read(name: &str, value: &str) -> Result<Vec<u8>, IndexError> {
    let path = path(value)?;
    fs::read(&path).map_err(|error| {
        IndexError::illegal_argument(format!(
            "IOException while reading {name}: file not readable"
        ))
        .with_caused_by(reason(&path, &error))
    })
}

/// The text of such a file.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` when it is not in UTF-8.
pub fn text(name: &str, bytes: Vec<u8>) -> Result<String, IndexError> {
    String::from_utf8(bytes).map_err(|_| {
        IndexError::illegal_argument(format!(
            "Unsupported character encoding detected while reading {name}: files must be UTF-8 encoded"
        ))
    })
}

/// Why the file at `path` cannot be read, which OpenSearch writes to its log only.
pub fn reason(path: &Path, error: &dyn Display) -> IndexError {
    IndexError::of(ErrorKind::Exception, format!("{}: {error}", path.display()))
}

/// `value` below `folder`; `None` when it leads out of it. Links are followed: someone put them there.
fn below(folder: &Path, value: &str) -> Option<PathBuf> {
    let folder = plain(&path::absolute(folder).ok()?);
    let path = plain(&folder.join(value));
    (!value.contains('\0') && path.starts_with(&folder)).then_some(path)
}

/// `path` without its `.` and `..`.
fn plain(path: &Path) -> PathBuf {
    let mut plain = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => _ = plain.pop(),
            part => plain.push(part),
        }
    }
    plain
}

/// The lines of `text` as Java's `BufferedReader` has them, which end with `\n`, `\r` or both.
pub fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split_inclusive(['\n', '\r'])
        .scan(false, |after_return, line| {
            let is_rest = *after_return && line == "\n";
            *after_return = line.ends_with('\r');
            Some((!is_rest).then(|| line.trim_end_matches(['\n', '\r'])))
        })
        .flatten()
}

#[cfg(test)]
mod tests;
