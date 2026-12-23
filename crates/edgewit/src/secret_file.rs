//! Files that hold secrets (TLS private keys): a startup warning when other users may read them,
//! or anyone but their owner may change them.

pub mod password;

use std::{os::unix::fs::PermissionsExt, path::Path};

/// The permission bits that expose a secret file: read for others, write for the group or others.
const EXPOSING: u32 = 0o026;

/// A warning naming `key` when the file at `path` is readable by every user or writable by more than its owner. A
/// file that cannot be read gets none: loading it reports that.
#[must_use]
pub fn exposure_warning(path: &Path, key: &str) -> Option<String> {
    let mode = std::fs::metadata(path).ok()?.permissions().mode();
    exposes(mode).then(|| {
        format!(
            "{key} {} has mode {:o}: other users can read or change it; make it readable by its owner only (chmod \
             600), or set `mode: 0400` on a Docker or Kubernetes secret",
            path.display(),
            mode & 0o777
        )
    })
}

/// Whether permission bits `mode` expose a secret.
fn exposes(mode: u32) -> bool {
    mode & EXPOSING != 0
}

#[cfg(test)]
mod tests;
