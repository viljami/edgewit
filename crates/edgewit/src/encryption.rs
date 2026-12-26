//! `encryption.*`: the key files that `data_dir` (ADR 0160) and snapshot repositories (ADR 0167) are encrypted with. The
//! encryption itself is [`edgewit_core::vault`].

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use edgewit_core::{
    ingest::geo,
    vault::{
        self, Vault,
        keyring::{Keyring, Keys, MasterKey},
    },
};
use serde::Deserialize;

use crate::config::Config;

/// `encryption.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Encryption {
    /// A file with the master key. Everything in `data_dir` is encrypted when it is set.
    pub key_file: Option<PathBuf>,
    /// A file with the key that snapshot repositories are encrypted with, the same on every node that uses them.
    pub repository_key_file: Option<PathBuf>,
    /// The file with the master key from before `key_file`.
    pub old_key_file: Option<PathBuf>,
    /// A file with another key that opens what repositories hold; nothing is written with it.
    pub repository_read_key_file: Option<PathBuf>,
    /// Decrypts `data_dir` at the start.
    pub decrypt: bool,
}

impl Encryption {
    /// The setting that does nothing without another one, and what it needs.
    #[must_use]
    pub fn check(&self) -> Option<(&'static str, String)> {
        let missing = [
            (
                self.key_file.is_none() && (self.old_key_file.is_some() || self.decrypt),
                "encryption.key_file",
                "encryption.old_key_file and encryption.decrypt",
            ),
            (
                self.repository_key_file.is_none() && self.repository_read_key_file.is_some(),
                "encryption.repository_key_file",
                "encryption.repository_read_key_file",
            ),
        ];
        let (_, key, with) = missing.into_iter().find(|(missing, ..)| *missing)?;
        Some((key, format!("is needed with {with}")))
    }
}

/// What the key file at `path`, the value of `setting`, holds, read by `parse`.
///
/// # Errors
///
/// It cannot be read, holds no key, or lies in `data_dir`, where it protects nothing.
fn read<T>(
    path: &Path,
    setting: &str,
    data_dir: &Path,
    parse: impl FnOnce(&str) -> Result<T, String>,
) -> Result<T, String> {
    let failed = |reason: String| format!("{setting} {}: {reason}", path.display());
    let text = std::fs::read_to_string(path).map_err(|err| failed(err.to_string()))?;
    let key = parse(&text).map_err(failed)?;
    if is_inside(path, data_dir) {
        return Err(failed(
            "must be outside data_dir: whoever has the disk would have the key too".to_owned(),
        ));
    }
    Ok(key)
}

/// What seals snapshot repositories (ADR 0167), if `encryption.repository_key_file` is set.
///
/// # Errors
///
/// The key file cannot be used.
pub fn of_repositories(config: &Config) -> Result<Option<Arc<Vault>>, String> {
    let Some(path) = &config.encryption.repository_key_file else {
        if config.encryption.key_file.is_some() {
            tracing::info!(
                "snapshots are not encrypted: encryption.repository_key_file is not set"
            );
        }
        return Ok(None);
    };
    let setting = "encryption.repository_key_file";
    let mut keys = read(path, setting, &config.data_dir, Keys::shared)?;
    if let Some(path) = &config.encryption.repository_read_key_file {
        let setting = "encryption.repository_read_key_file";
        keys = keys.after(read(path, setting, &config.data_dir, Keys::shared)?);
    }
    Ok(Some(Arc::new(Vault::new(keys))))
}

/// Opens `data_dir` with the key in `encryption.key_file`, and encrypts what it holds on the first start with one, or
/// decrypts it with `encryption.decrypt`.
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
    let master = read(path, "encryption.key_file", data_dir, MasterKey::parse)?;
    let plain = plain_dirs(config);
    if let Some((key, dir)) = plain.iter().find(|(_, dir)| is_inside(data_dir, dir)) {
        return Err(format!(
            "{key} {} holds data_dir, which encryption.key_file encrypts: give it a directory of its own",
            dir.display()
        ));
    }
    let plain: Vec<PathBuf> = plain.into_iter().map(|(_, dir)| dir).collect();
    let failed = |err| format!("cannot open the encrypted data_dir: {err}");
    if let Some(path) = &config.encryption.old_key_file {
        let old = read(path, "encryption.old_key_file", data_dir, MasterKey::parse)?;
        if Keyring::change(data_dir, &old, &master).map_err(failed)? {
            tracing::info!("changed the key: encryption.old_key_file is not needed any more");
        }
    }
    if config.encryption.decrypt {
        vault::decrypt(data_dir, &master, &plain).map_err(failed)?;
        tracing::warn!(
            "data_dir is not encrypted: remove encryption.key_file and encryption.decrypt"
        );
        return Ok(());
    }
    vault::unlock(data_dir, &master, &plain).map_err(failed)
}

/// The directories whose files Edgewit shares, by the setting that names them, which stay plain also inside `data_dir`:
/// other nodes read the snapshot repositories, and people put the databases of the `geoip` processor and the files of analyzers there.
fn plain_dirs(config: &Config) -> Vec<(&'static str, PathBuf)> {
    let repos = config.path.repo.iter().cloned();
    let mut dirs: Vec<_> = repos.map(|dir| ("path.repo", dir)).collect();
    let databases = config.ingest.geoip.database_path.clone();
    let databases = databases.unwrap_or_else(|| config.data_dir.join(geo::DIR));
    dirs.push(("ingest.geoip.database_path", databases));
    dirs.push(("path.analysis", config.analysis_dir()));
    dirs.push(("data_dir", config.data_dir.join(crate::ml::local::DIR)));
    dirs
}

/// Whether `path` is `dir` or in it, links resolved. A path that does not exist is in nothing.
fn is_inside(path: &Path, dir: &Path) -> bool {
    match (path.canonicalize(), dir.canonicalize()) {
        (Ok(path), Ok(dir)) => path.starts_with(dir),
        _ => false,
    }
}
