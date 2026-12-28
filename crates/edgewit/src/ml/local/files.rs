//! The files of the models that run on this node: `<data_dir>/_ml/models/<sha256 of the archive>/`.

use std::{
    collections::HashSet,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

use edgewit_encoder::package;
use edgewit_ml::{
    Refusal,
    local::{Content, Function},
    model::Source,
    registry::Registry,
};

use super::{Local, blocking, chunks, download::Address, unusable};
use crate::{cluster_settings::Store, ml::settings, node::Node};

/// The directory below `data_dir`. What is in it came from elsewhere, and is not encrypted.
pub const DIR: &str = "_ml/models";

/// The most bytes that an archive has, and that it unpacks to, as in OpenSearch.
const MOST: u64 = 4 * 1024 * 1024 * 1024;

/// The most bytes that the description of a pretrained model has.
const MOST_SAID: u64 = 1024 * 1024;

/// The files that are being written.
const ARCHIVE: &str = ".archive";
const UNPACKED: &str = ".unpacked";

fn broken(err: &io::Error) -> Refusal {
    Refusal::status(
        500,
        format!("the files of the model cannot be written: {err}"),
    )
}

/// Whether `hash` is a SHA-256, which is the name of a directory.
fn is_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
}

impl Local {
    /// The directory with the files of the model `id` with this `content`, which are fetched when this node does not have them.
    ///
    /// # Errors
    ///
    /// They cannot be fetched, or are no longer what was registered.
    pub(super) async fn unpacked(
        &self,
        node: &Node,
        id: &str,
        (content, hash): (&Content, &str),
    ) -> Result<PathBuf, Refusal> {
        if !is_hash(hash) {
            return Err(Refusal::bad("the model has no content"));
        }
        let dir = node.data_dir.join(DIR).join(hash);
        if dir.exists() {
            return Ok(dir);
        }
        let _disk = self.disk.lock().await;
        let mut content = content.clone();
        if let Some(total) = content.total_chunks {
            let root = node.data_dir.join(DIR);
            let archive = created(&root)?;
            let gathered = chunks::gather(node, (id, total), &archive, MOST).await;
            unpacked(&root, gathered, &mut content).await?;
        } else {
            self.fetch(node, &mut content).await?;
        }
        Ok(dir)
    }

    /// Fetches the archive of `content` and unpacks it, and notes its hash and its size. The caller holds `disk`.
    ///
    /// # Errors
    ///
    /// It cannot be fetched, is no archive with a model, or is not the one that the hash belongs to.
    pub(super) async fn fetch(&self, node: &Node, content: &mut Content) -> Result<(), Refusal> {
        let url = content.url.clone().unwrap_or_default();
        let after = url.strip_prefix(self.repository.trim_end_matches('/'));
        let is_ours = after.is_some_and(|path| path.starts_with('/'));
        let root = node.data_dir.join(DIR);
        let address = self.address(&node.settings, is_ours);
        let archive = created(&root)?;
        let fetched = node.ml.fetch(&address, &url, &archive, MOST).await;
        unpacked(&root, fetched, content).await
    }

    /// What the repository of pretrained models says about the one in its directory `url`. The caller holds `disk`.
    ///
    /// # Errors
    ///
    /// It has no such model.
    pub(super) async fn said(&self, node: &Node, url: &str) -> Result<serde_json::Value, Refusal> {
        let root = node.data_dir.join(DIR);
        let file = created(&root)?;
        let address = self.address(&node.settings, true);
        let url = format!("{url}/config.json");
        node.ml.fetch(&address, &url, &file, MOST_SAID).await?;
        let read = fs::read(&file).map_err(|err| broken(&err))?;
        let _ = fs::remove_file(&file);
        serde_json::from_slice(&read)
            .map_err(|err| Refusal::bad(format!("the config.json of the model is damaged: {err}")))
    }

    /// Where archives may come from. The operator of the node chose the repository, so it may be anywhere.
    pub(super) fn address(&self, settings: &Store, is_ours: bool) -> Address {
        Address {
            trusted: (!is_ours).then(|| {
                let trusted = settings.get(settings::TRUSTED_URL);
                trusted.unwrap_or_else(|| settings::DEFAULT_TRUSTED_URL.to_owned())
            }),
            is_private: is_ours || settings.is_on(settings::PRIVATE),
            path: self.path.clone(),
        }
    }
}

/// Where the archive of a model is written, below `root`, which is made.
fn created(root: &Path) -> Result<PathBuf, Refusal> {
    let made = edgewit_core::atomic_file::create_dir_all(root);
    made.map_err(|err| broken(&err))?;
    Ok(root.join(ARCHIVE))
}

/// Unpacks the archive below `root`, whose size and hash are in `written`, notes both in `content`, and removes it.
///
/// # Errors
///
/// It could not be written, is no archive with a model, or is not the one that `content` names.
async fn unpacked(
    root: &Path,
    written: Result<(u64, String), Refusal>,
    content: &mut Content,
) -> Result<(), Refusal> {
    let archive = root.join(ARCHIVE);
    let unpacked = async {
        let (size, hash) = written?;
        let expected = content.model_content_hash_value.as_deref();
        if expected.is_some_and(|expected| !expected.eq_ignore_ascii_case(&hash)) {
            return Err(Refusal::bad("model content changed"));
        }
        let (from, to) = (archive.clone(), root.join(&hash));
        let needs_model = content.function != Function::SparseTokenize;
        blocking(move || unpack(&from, &to, needs_model)).await??;
        content.model_content_size_in_bytes = size;
        content.model_content_hash_value = Some(hash);
        Ok(())
    };
    let unpacked = unpacked.await;
    let _ = fs::remove_file(&archive);
    unpacked
}

/// Unpacks the archive `from` into the directory `to`, which is there only when all of it is.
fn unpack(from: &Path, to: &Path, needs_model: bool) -> Result<(), Refusal> {
    if to.exists() {
        return Ok(());
    }
    let part = to.with_file_name(UNPACKED);
    let _ = fs::remove_dir_all(&part);
    fs::create_dir_all(&part).map_err(|err| broken(&err))?;
    let archive = File::open(from).map_err(|err| broken(&err))?;
    package::unpack(archive, &part, MOST, needs_model).map_err(|error| unusable(&error))?;
    fs::rename(&part, to).map_err(|err| broken(&err))
}

/// Removes the files that no model of `registry` has.
///
/// # Errors
///
/// They cannot be listed or removed.
pub(super) fn remove_unknown(data_dir: &Path, registry: &Registry) -> io::Result<()> {
    let entries = match fs::read_dir(data_dir.join(DIR)) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        entries => entries?,
    };
    let known: HashSet<&str> = registry
        .models
        .iter()
        .filter_map(|(_, model)| match &model.source {
            Source::Content(content) => content.model_content_hash_value.as_deref(),
            _ => None,
        })
        .collect();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        if name.to_str().is_some_and(|name| known.contains(name)) {
            continue;
        }
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(entry.path())?;
        } else {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
