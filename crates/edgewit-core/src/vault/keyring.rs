//! The keys of a vault (ADR 0160). The master key comes from a file outside `data_dir` and never touches the disk
//! there. It only encrypts the data keys, which are random and kept in `<data_dir>/encryption.json`; the data keys
//! encrypt the files.

use std::{io, path::Path};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use ring::{
    aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey},
    hkdf, hmac,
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

/// The key a key file holds: 32 bytes as 64 hexadecimal digits or in Base64, with or without white space around it.
///
/// # Errors
///
/// The text is no such key. The message never quotes it.
fn parse(text: &str) -> Result<[u8; KEY], String> {
    let text = text.trim();
    from_hex(text)
        .or_else(|| BASE64_STANDARD.decode(text).ok())
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| {
            "must hold 32 random bytes as 64 hexadecimal digits or in Base64, as `openssl rand -hex 32` prints them"
                .to_owned()
        })
}

impl MasterKey {
    /// The key that `text`, a key file's content, holds.
    ///
    /// # Errors
    ///
    /// The text is no such key. The message never quotes it.
    pub fn parse(text: &str) -> Result<Self, String> {
        let key = UnboundKey::new(&AES_256_GCM, &parse(text)?);
        key.map(|key| Self(LessSafeKey::new(key)))
            .map_err(|_| "cannot be used as a key".to_owned())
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

    /// `data_key` as [`FILE`] holds it.
    fn wrapped(&self, id: u32, data_key: &[u8; KEY]) -> io::Result<Wrapped> {
        let key = self.wrap(id, data_key)?;
        Ok(Wrapped { id, key })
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

impl Stored {
    /// The data keys by id; `None` when `master` is not the key that encrypted them.
    fn open(&self, master: &MasterKey) -> Option<Vec<(u32, [u8; KEY])>> {
        let keys = self.keys.iter();
        keys.map(|wrapped| Some((wrapped.id, master.unwrap(wrapped.id, &wrapped.key)?)))
            .collect()
    }
}

/// A data key, encrypted with the master key.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Wrapped {
    id: u32,
    key: String,
}

/// The keys that files' keys are derived from, by id, oldest first; never empty.
#[derive(Clone)]
pub struct Keys(Vec<(u32, hkdf::Prk)>);

impl Keys {
    /// The key in `text`, a key file's content, itself, for files that others who have the key read. Its id is derived
    /// from it, so a file says which key it needs.
    ///
    /// # Errors
    ///
    /// The text is no key. The message never quotes it.
    pub fn shared(text: &str) -> Result<Self, String> {
        let key = prk(&parse(text)?);
        let id = signer(&key, "key id")
            .map(|signer| hmac::sign(&signer, b""))
            .map_err(|err| err.to_string())?;
        let id = id.as_ref().first_chunk().copied().unwrap_or_default();
        Ok(Self(vec![(u32::from_le_bytes(id), key)]))
    }

    /// These keys, and before them those of `old`, which only open what they sealed.
    #[must_use]
    pub fn after(self, old: Self) -> Self {
        Self([old.0, self.0].concat())
    }

    /// The id of the key that new files are sealed with.
    #[must_use]
    pub fn newest(&self) -> u32 {
        self.0.last().map_or(0, |(id, _)| *id)
    }

    /// The key `id`.
    #[must_use]
    pub fn get(&self, id: u32) -> Option<&hkdf::Prk> {
        self.0
            .iter()
            .find(|(known, _)| *known == id)
            .map(|(_, key)| key)
    }

    /// The names of `content` that only those with a key can tell from its bytes, the newest key's first.
    pub fn names(&self, content: &[u8]) -> impl Iterator<Item = io::Result<hmac::Tag>> {
        let keys = self.0.iter().rev();
        keys.map(|(_, key)| Ok(hmac::sign(&signer(key, "content name")?, content)))
    }
}

/// The key derived from `key` to sign with for `purpose`.
fn signer(key: &hkdf::Prk, purpose: &str) -> io::Result<hmac::Key> {
    key.expand(&[b"edgewit ", purpose.as_bytes()], hmac::HMAC_SHA256)
        .map(hmac::Key::from)
        .map_err(|_| io::Error::other("cannot derive a key"))
}

/// The data keys of a directory, and the file they are in.
pub struct Keyring {
    stored: Stored,
    keys: Keys,
}

impl Keyring {
    /// The data keys of `data_dir`, or `None` when it has none yet.
    ///
    /// # Errors
    ///
    /// The file cannot be read or is of a newer format, or `master` is not the key that encrypted it.
    pub fn load(data_dir: &Path, master: &MasterKey) -> io::Result<Option<Self>> {
        let Some(stored) = read(data_dir)? else {
            return Ok(None);
        };
        let keys = stored.open(master).ok_or_else(|| {
            let reason = "encryption.key_file does not hold the key this data was encrypted with";
            invalid(data_dir, reason)
        })?;
        let keys = keys.iter().map(|(id, key)| (*id, prk(key))).collect();
        Ok(Some(Self {
            stored,
            keys: Keys(keys),
        }))
    }

    /// Encrypts the data keys of `data_dir` with `new`, when it is `old` that encrypted them, and adds one: what is written
    /// from now on does not open with a copy of the file from before. Returns whether it did.
    ///
    /// # Errors
    ///
    /// The file cannot be read or written, or is of a newer format, or the system has no randomness.
    pub fn change(data_dir: &Path, old: &MasterKey, new: &MasterKey) -> io::Result<bool> {
        let Some(stored) = read(data_dir)? else {
            return Ok(false);
        };
        if stored.open(new).is_some() {
            return Ok(false);
        }
        let Some(mut keys) = stored.open(old) else {
            return Ok(false);
        };
        let last = keys.iter().map(|(id, _)| *id).max().unwrap_or(0);
        keys.push((last + 1, random()?));
        let keys = keys.iter().map(|(id, key)| new.wrapped(*id, key));
        let keys = keys.collect::<io::Result<_>>()?;
        save(data_dir, &Stored { keys, ..stored })?;
        Ok(true)
    }

    /// Makes the first data key of `data_dir` and saves it.
    ///
    /// # Errors
    ///
    /// The system has no randomness, or the file cannot be written.
    pub fn create(data_dir: &Path, master: &MasterKey) -> io::Result<Self> {
        let (id, key) = (1, random()?);
        let ring = Self {
            stored: Stored {
                version: VERSION,
                converted: false,
                keys: vec![master.wrapped(id, &key)?],
            },
            keys: Keys(vec![(id, prk(&key))]),
        };
        save(data_dir, &ring.stored)?;
        Ok(ring)
    }

    /// Whether every file in the directory was sealed.
    #[must_use]
    pub fn is_converted(&self) -> bool {
        self.stored.converted
    }

    /// Records whether every file in `data_dir` is sealed.
    ///
    /// # Errors
    ///
    /// The file cannot be written.
    pub fn set_converted(&self, data_dir: &Path, converted: bool) -> io::Result<()> {
        save(
            data_dir,
            &Stored {
                converted,
                ..self.stored.clone()
            },
        )
    }

    /// The data keys, ready to use.
    #[must_use]
    pub fn keys(&self) -> Keys {
        self.keys.clone()
    }
}

/// `key` as files' keys are derived from it. It is random, so it needs no extraction.
fn prk(key: &[u8; KEY]) -> hkdf::Prk {
    hkdf::Prk::new_less_safe(hkdf::HKDF_SHA256, key)
}

/// A new data key.
fn random() -> io::Result<[u8; KEY]> {
    let mut key = [0; KEY];
    getrandom::fill(&mut key).map_err(io::Error::other)?;
    Ok(key)
}

/// What is wrong with [`FILE`].
fn invalid(data_dir: &Path, reason: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("{}: {reason}", data_dir.join(FILE).display()),
    )
}

/// [`FILE`] in `data_dir`, if it is there.
fn read(data_dir: &Path) -> io::Result<Option<Stored>> {
    let bytes = match std::fs::read(data_dir.join(FILE)) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    let stored: Stored =
        serde_json::from_slice(&bytes).map_err(|err| invalid(data_dir, &err.to_string()))?;
    if stored.version != VERSION || stored.keys.is_empty() {
        return Err(invalid(data_dir, "this release does not know its format"));
    }
    Ok(Some(stored))
}

fn save(data_dir: &Path, stored: &Stored) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(stored).map_err(io::Error::other)?;
    atomic_file::write_plain(data_dir, FILE, &bytes)
}

#[cfg(test)]
mod tests;
