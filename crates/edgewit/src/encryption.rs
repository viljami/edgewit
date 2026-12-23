//! `encryption.*` (ADR 0160): the key file `data_dir` is encrypted with. The encryption itself is
//! [`edgewit_core::vault`].

use std::path::{Path, PathBuf};

use edgewit_core::{
    ingest::geo,
    vault::{self, keyring::MasterKey},
};
use serde::Deserialize;

use crate::config::Config;

/// `encryption.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Encryption {
    /// A file with the master key. Everything in `data_dir` is encrypted when it is set.
    pub key_file: Option<PathBuf>,
}

/// Opens `data_dir` with the key in `encryption.key_file`, and encrypts what it holds on the first start with one.
/// Does nothing without a key file. To be called before anything reads `data_dir`, `node.json` excepted.
///
/// # Errors
///
/// `data_dir` is encrypted and there is no key file, the key file cannot be read, holds no key or another one, or lies
/// where it protects nothing, or `data_dir` cannot be read or written.
pub fn unlock(config: &Config) -> Result<(), String> {
    let data_dir = &config.data_dir;
    let Some(path) = &config.encryption.key_file else {
        if vault::is_encrypted(data_dir) {
            return Err(format!(
                "{} is encrypted: set encryption.key_file to the file with its key",
                data_dir.display()
            ));
        }
        return Ok(());
    };
    let failed = |reason: String| format!("encryption.key_file {}: {reason}", path.display());
    let text = std::fs::read_to_string(path).map_err(|err| failed(err.to_string()))?;
    let master = MasterKey::parse(&text).map_err(failed)?;
    if is_inside(path, data_dir) {
        return Err(failed(
            "must be outside data_dir: whoever has the disk would have the key too".to_owned(),
        ));
    }
    let plain = plain_dirs(config);
    if let Some((key, dir)) = plain.iter().find(|(_, dir)| is_inside(data_dir, dir)) {
        return Err(format!(
            "{key} {} holds data_dir, which encryption.key_file encrypts: give it a directory of its own",
            dir.display()
        ));
    }
    let plain: Vec<PathBuf> = plain.into_iter().map(|(_, dir)| dir).collect();
    vault::unlock(data_dir, &master, &plain)
        .map_err(|err| format!("cannot open the encrypted data_dir: {err}"))
}

/// The directories whose files Edgewit shares, by the setting that names them, which stay plain also inside `data_dir`:
/// other nodes read the snapshot repositories, and people put the databases of the `geoip` processor there.
fn plain_dirs(config: &Config) -> Vec<(&'static str, PathBuf)> {
    let repos = config.path.repo.iter().cloned();
    let mut dirs: Vec<_> = repos.map(|dir| ("path.repo", dir)).collect();
    let databases = config.ingest.geoip.database_path.clone();
    let databases = databases.unwrap_or_else(|| config.data_dir.join(geo::DIR));
    dirs.push(("ingest.geoip.database_path", databases));
    dirs
}

/// Whether `path` is `dir` or in it, links resolved. A path that does not exist is in nothing.
fn is_inside(path: &Path, dir: &Path) -> bool {
    match (path.canonicalize(), dir.canonicalize()) {
        (Ok(path), Ok(dir)) => path.starts_with(dir),
        _ => false,
    }
}
