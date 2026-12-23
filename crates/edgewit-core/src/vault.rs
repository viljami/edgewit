//! Encryption of `data_dir` (ADR 0160). [`unlock`] reads the master key and says which directory it is for; from then
//! on every file written under it is sealed ([`format`]), by the few places that write files: [`crate::atomic_file`],
//! the write-ahead log and the index directory. Each asks [`of`] for the vault of its path, so nothing that keeps a
//! file has to know about encryption. Without a vault they write plain files, as before.

pub mod cache;
pub mod convert;
pub mod format;
pub mod keyring;

use std::{
    io::{self, Write as _},
    path::{Path, PathBuf},
    sync::{Arc, PoisonError, RwLock},
};

use cache::Cache;
use format::{Cipher, FileKey, HEADER, Header, Kind, Sealer};
use keyring::{Keyring, Keys, MasterKey};

/// How many bytes of decrypted index files are kept in memory, for all indices of the node.
const CACHE_BYTES: usize = 64 << 20;

/// What seals and opens files: a directory's data keys, or a key that is shared.
pub struct Vault {
    pub keys: Keys,
    cipher: Cipher,
    /// Decrypted parts of index files.
    pub cache: Cache,
}

impl Vault {
    #[must_use]
    pub fn new(keys: Keys) -> Self {
        Self {
            keys,
            cipher: Cipher::fastest(),
            cache: Cache::new(CACHE_BYTES),
        }
    }

    /// The header of a new file and the key to write it with.
    ///
    /// # Errors
    ///
    /// The system has no randomness.
    pub fn create(&self, kind: Kind) -> io::Result<(Header, FileKey)> {
        let header = Header::new(self.cipher, kind, self.keys.newest())?;
        let key = self.open(&header)?;
        Ok((header, key))
    }

    /// `content` as a sealed file.
    ///
    /// # Errors
    ///
    /// The system has no randomness.
    pub fn seal(&self, content: &[u8]) -> io::Result<Vec<u8>> {
        let (header, key) = self.create(Kind::File)?;
        let mut sealer = Sealer::new(Vec::new(), &header, key)?;
        sealer.write_all(content)?;
        sealer.finish().map(std::mem::take)
    }

    /// The key of the file that starts with `header`.
    ///
    /// # Errors
    ///
    /// The file was sealed with a data key this vault does not have.
    pub fn open(&self, header: &Header) -> io::Result<FileKey> {
        let key = self.keys.get(header.key_id).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("sealed with the unknown data key {}", header.key_id),
            )
        })?;
        FileKey::derive(key, header)
    }
}

/// Never shows a key.
impl std::fmt::Debug for Vault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vault")
            .field("cipher", &self.cipher)
            .finish_non_exhaustive()
    }
}

/// A directory whose files are sealed.
struct Sealed {
    /// The directory, as configured and with its links resolved.
    dirs: [PathBuf; 2],
    /// Directories inside it whose files stay as they are written: snapshot repositories, which other nodes read.
    except: Vec<PathBuf>,
    vault: Arc<Vault>,
}

/// The unlocked directories of this process: one, but for tests that run several nodes.
static UNLOCKED: RwLock<Vec<Sealed>> = RwLock::new(Vec::new());

/// The vault that files at `path` are sealed with, if they are.
#[must_use]
pub fn of(path: &Path) -> Option<Arc<Vault>> {
    let unlocked = UNLOCKED.read().unwrap_or_else(PoisonError::into_inner);
    unlocked
        .iter()
        .find(|sealed| {
            sealed.dirs.iter().any(|dir| path.starts_with(dir))
                && !sealed.except.iter().any(|dir| path.starts_with(dir))
        })
        .map(|sealed| Arc::clone(&sealed.vault))
}

/// The content of a file that holds `bytes`: `bytes` themselves, unless they are sealed.
///
/// # Errors
///
/// They are sealed, and there is no `vault`, or it cannot open them.
pub fn content(vault: Option<&Vault>, bytes: Vec<u8>) -> io::Result<Vec<u8>> {
    let Some(header) = Header::read(&bytes)? else {
        return Ok(bytes);
    };
    let vault = vault.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "the file is encrypted: set encryption.key_file",
        )
    })?;
    let len = format::content_len(bytes.len() as u64)?;
    format::open_chunks(&vault.open(&header)?, &bytes[HEADER..], 0, len)
}

/// Whether `data_dir` was encrypted, so it cannot be used without its master key.
#[must_use]
pub fn is_encrypted(data_dir: &Path) -> bool {
    data_dir.join(keyring::FILE).exists()
}

/// `data_dir` with its links resolved, and the directories `except` in every way a path may name them.
fn places(data_dir: &Path, except: &[PathBuf]) -> io::Result<(PathBuf, Vec<PathBuf>)> {
    let resolved = data_dir.canonicalize()?;
    let mut plain = Vec::new();
    for dir in except {
        // One that does not exist yet has no links to resolve, but `data_dir` may.
        plain.extend(dir.canonicalize());
        plain.extend(dir.strip_prefix(data_dir).map(|rest| resolved.join(rest)));
        plain.push(dir.clone());
    }
    Ok((resolved, plain))
}

/// Fails when a file of `data_dir`, which has no data keys, is sealed: they are lost then.
fn check_plain(data_dir: &Path, resolved: &Path, plain: &[PathBuf]) -> io::Result<()> {
    match convert::find_sealed(resolved, plain)? {
        None => Ok(()),
        Some(path) => Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!(
                "{} is encrypted, and {}, which holds its key, is missing",
                path.display(),
                data_dir.join(keyring::FILE).display()
            ),
        )),
    }
}

/// Opens the vault of `data_dir` with `master`, making its data key on the first start, and encrypts the files that are
/// still plain, those Edgewit made. The directories `except` inside it stay plain. To be called before anything else
/// opens `data_dir`.
///
/// # Errors
///
/// `master` is not the key `data_dir` was encrypted with, its data keys are gone, or a file cannot be read or written.
pub fn unlock(data_dir: &Path, master: &MasterKey, except: &[PathBuf]) -> io::Result<()> {
    crate::atomic_file::create_dir_all(data_dir)?;
    let (resolved, plain) = places(data_dir, except)?;
    let keyring = if let Some(keyring) = Keyring::load(data_dir, master)? {
        keyring
    } else {
        check_plain(data_dir, &resolved, &plain)?;
        Keyring::create(data_dir, master)?
    };
    let vault = Arc::new(Vault::new(keyring.keys()));
    if !keyring.is_converted() {
        let files = convert::seal_all(&resolved, &plain, &vault)?;
        tracing::info!("encrypted {files} files in {}", data_dir.display());
        for name in convert::foreign(&resolved, &plain)? {
            tracing::warn!(
                "{} is not encrypted, because Edgewit did not make it",
                data_dir.join(name).display()
            );
        }
        keyring.set_converted(data_dir, true)?;
    }
    tracing::info!(
        "{} is encrypted with {}",
        data_dir.display(),
        vault.cipher.name()
    );
    let mut unlocked = UNLOCKED.write().unwrap_or_else(PoisonError::into_inner);
    unlocked.retain(|sealed| sealed.dirs[1] != resolved);
    unlocked.push(Sealed {
        dirs: [data_dir.to_owned(), resolved],
        except: plain,
        vault,
    });
    Ok(())
}

/// Decrypts every file in `data_dir`, then removes its data keys; as [`unlock`], a start that is stopped goes on at the
/// next. Does nothing when `data_dir` is not encrypted.
///
/// # Errors
///
/// Those of [`unlock`].
pub fn decrypt(data_dir: &Path, master: &MasterKey, except: &[PathBuf]) -> io::Result<()> {
    crate::atomic_file::create_dir_all(data_dir)?;
    let (resolved, plain) = places(data_dir, except)?;
    let Some(keyring) = Keyring::load(data_dir, master)? else {
        return check_plain(data_dir, &resolved, &plain);
    };
    // A start without `encryption.decrypt` then seals again what this one opened.
    keyring.set_converted(data_dir, false)?;
    let files = convert::open_all(&resolved, &plain, &Vault::new(keyring.keys()))?;
    std::fs::remove_file(data_dir.join(keyring::FILE))?;
    crate::atomic_file::sync_dir(data_dir)?;
    tracing::info!("decrypted {files} files in {}", data_dir.display());
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests;
