//! The keys of a vault (ADR 0160). The master key comes from a file outside `data_dir` and never touches the disk
//! there. It only encrypts the data keys, which are random and kept in `<data_dir>/encryption.json`; the data keys
//! encrypt the files.

use std::{io, path::Path};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use ring::{
    aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey},
    hkdf,
};
use serde::{Deserialize, Serialize};

use crate::atomic_file;

/// The file of the data keys. Not sealed itself: the data keys in it are encrypted.
pub const FILE: &str = "encryption.json";

/// The bytes of a key.
const KEY: usize = 32;

/// The format of [`FILE`].
const VERSION: u32 = 1;

/// The key that encrypts the data keys.
pub struct MasterKey(LessSafeKey);

impl MasterKey {
    /// The key a key file holds: 32 bytes as 64 hexadecimal digits or in Base64, with or without white space around it.
    ///
    /// # Errors
    ///
    /// The text is no such key. The message never quotes it.
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        let bytes = from_hex(text).or_else(|| BASE64_STANDARD.decode(text).ok());
        bytes
            .filter(|bytes| bytes.len() == KEY)
            .and_then(|bytes| UnboundKey::new(&AES_256_GCM, &bytes).ok())
            .map(|key| Self(LessSafeKey::new(key)))
            .ok_or_else(|| {
                "must hold 32 random bytes as 64 hexadecimal digits or in Base64, as `openssl rand -hex 32` prints them"
                    .to_owned()
            })
    }

    /// `data_key` encrypted as key `id`, after its random nonce.
    fn wrap(&self, id: u32, data_key: &[u8; KEY]) -> io::Result<String> {
        let mut nonce = [0; NONCE_LEN];
        getrandom::fill(&mut nonce).map_err(io::Error::other)?;
        let mut sealed = data_key.to_vec();
        self.0
            .seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), aad(id), &mut sealed)
            .map_err(|_| io::Error::other("cannot encrypt a data key"))?;
        Ok(BASE64_STANDARD.encode([nonce.as_slice(), &sealed].concat()))
    }

    /// The data key `id` that `wrapped` holds; `None` when this is not the key it was encrypted with.
    fn unwrap(&self, id: u32, wrapped: &str) -> Option<[u8; KEY]> {
        let bytes = BASE64_STANDARD.decode(wrapped).ok()?;
        let (nonce, sealed) = bytes.split_first_chunk::<NONCE_LEN>()?;
        let mut sealed = sealed.to_vec();
        self.0
            .open_in_place(Nonce::assume_unique_for_key(*nonce), aad(id), &mut sealed)
            .ok()?
            .as_ref()
            .try_into()
            .ok()
    }
}

/// Never shows the key.
impl std::fmt::Debug for MasterKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MasterKey")
    }
}

/// What a wrapped data key is bound to: its id.
fn aad(id: u32) -> Aad<String> {
    Aad::from(format!("edgewit data key {id}"))
}

/// The bytes that `text` writes in hexadecimal digits.
fn from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok())
        .collect()
}

/// [`FILE`]'s content.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Stored {
    version: u32,
    /// Whether every file in `data_dir` is sealed; until then the next start goes on sealing them.
    converted: bool,
    keys: Vec<Wrapped>,
}

/// A data key, encrypted with the master key.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Wrapped {
    id: u32,
    key: String,
}

/// The data keys, ready to use.
pub struct Keyring {
    stored: Stored,
    /// By id, oldest first; never empty.
    keys: Vec<(u32, hkdf::Prk)>,
}

impl Keyring {
    /// The data keys of `data_dir`, or `None` when it has none yet.
    ///
    /// # Errors
    ///
    /// The file cannot be read or is of a newer format, or `master` is not the key that encrypted it.
    pub fn load(data_dir: &Path, master: &MasterKey) -> io::Result<Option<Self>> {
        let path = data_dir.join(FILE);
        let invalid = |reason: String| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{}: {reason}", path.display()),
            )
        };
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err),
        };
        let stored: Stored =
            serde_json::from_slice(&bytes).map_err(|err| invalid(err.to_string()))?;
        if stored.version != VERSION || stored.keys.is_empty() {
            return Err(invalid("this release does not know its format".to_owned()));
        }
        let mut keys = Vec::new();
        for wrapped in &stored.keys {
            let key = master.unwrap(wrapped.id, &wrapped.key).ok_or_else(|| {
                invalid(
                    "encryption.key_file does not hold the key this data was encrypted with"
                        .to_owned(),
                )
            })?;
            keys.push((wrapped.id, prk(&key)));
        }
        Ok(Some(Self { stored, keys }))
    }

    /// Makes the first data key of `data_dir` and saves it.
    ///
    /// # Errors
    ///
    /// The system has no randomness, or the file cannot be written.
    pub fn create(data_dir: &Path, master: &MasterKey) -> io::Result<Self> {
        let mut key = [0; KEY];
        getrandom::fill(&mut key).map_err(io::Error::other)?;
        let id = 1;
        let ring = Self {
            stored: Stored {
                version: VERSION,
                converted: false,
                keys: vec![Wrapped {
                    id,
                    key: master.wrap(id, &key)?,
                }],
            },
            keys: vec![(id, prk(&key))],
        };
        save(data_dir, &ring.stored)?;
        Ok(ring)
    }

    /// Whether every file in the directory was sealed.
    #[must_use]
    pub fn is_converted(&self) -> bool {
        self.stored.converted
    }

    /// Records that every file in `data_dir` is sealed.
    ///
    /// # Errors
    ///
    /// The file cannot be written.
    pub fn set_converted(&self, data_dir: &Path) -> io::Result<()> {
        save(
            data_dir,
            &Stored {
                converted: true,
                ..self.stored.clone()
            },
        )
    }

    /// The id of the key that new files are sealed with.
    #[must_use]
    pub fn newest(&self) -> u32 {
        self.keys.last().map_or(0, |(id, _)| *id)
    }

    /// The data key `id`.
    #[must_use]
    pub fn get(&self, id: u32) -> Option<&hkdf::Prk> {
        self.keys
            .iter()
            .find(|(known, _)| *known == id)
            .map(|(_, key)| key)
    }
}

/// `key` as files' keys are derived from it. It is random, so it needs no extraction.
fn prk(key: &[u8; KEY]) -> hkdf::Prk {
    hkdf::Prk::new_less_safe(hkdf::HKDF_SHA256, key)
}

fn save(data_dir: &Path, stored: &Stored) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(stored).map_err(io::Error::other)?;
    atomic_file::write_plain(data_dir, FILE, &bytes)
}

#[cfg(test)]
mod tests;
