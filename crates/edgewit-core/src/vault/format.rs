//! A sealed file (ADR 0160): a 48-byte header, then the content in chunks of 4 KiB, each encrypted and authenticated on
//! its own, so a part of a file is read without the rest. Every file has its own key, derived from the data key and the
//! file's random salt, so a chunk's place in the file is a nonce that never repeats. The last chunk is marked in its
//! nonce, so a file cut at the end of a chunk is noticed.

use std::io::{self, Write};

use ring::{
    aead::{AES_256_GCM, Aad, Algorithm, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey},
    hkdf,
};

/// How a sealed file starts; the last byte is the version of the format.
const MAGIC: &[u8; 8] = b"EDGEWIT\x01";
/// The bytes of a header.
pub const HEADER: usize = 48;
/// Where the salt starts in a header.
const SALT: usize = 16;
/// The bytes of content in every chunk but the last.
pub const CHUNK: usize = 4096;
/// The bytes a chunk grows by: its authentication tag.
pub const TAG: usize = 16;
/// The bytes of a whole chunk in the file.
pub const SEALED_CHUNK: usize = CHUNK + TAG;

/// The cipher of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cipher {
    Aes256Gcm = 1,
    ChaCha20Poly1305 = 2,
}

impl Cipher {
    /// AES-256-GCM where the processor has instructions for it. Without them, as on a Raspberry Pi 4, ChaCha20-Poly1305
    /// is several times faster.
    #[must_use]
    pub fn fastest() -> Self {
        #[cfg(target_arch = "x86_64")]
        let aes = std::arch::is_x86_feature_detected!("aes");
        #[cfg(target_arch = "aarch64")]
        let aes = std::arch::is_aarch64_feature_detected!("aes");
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        let aes = false;
        if aes {
            Self::Aes256Gcm
        } else {
            Self::ChaCha20Poly1305
        }
    }

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Aes256Gcm => "AES-256-GCM",
            Self::ChaCha20Poly1305 => "ChaCha20-Poly1305",
        }
    }

    fn algorithm(self) -> &'static Algorithm {
        match self {
            Self::Aes256Gcm => &AES_256_GCM,
            Self::ChaCha20Poly1305 => &CHACHA20_POLY1305,
        }
    }
}

/// What follows the header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The content in chunks.
    File = 1,
    /// Appends of a write-ahead log ([`crate::wal`]).
    Log = 2,
}

/// The start of a sealed file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub cipher: Cipher,
    pub kind: Kind,
    /// The data key the file's own key comes from.
    pub key_id: u32,
    /// Random, so no two files have the same key.
    pub salt: [u8; HEADER - SALT],
}

impl Header {
    /// The header of a new file.
    ///
    /// # Errors
    ///
    /// The system has no randomness.
    pub fn new(cipher: Cipher, kind: Kind, key_id: u32) -> io::Result<Self> {
        let mut salt = [0; HEADER - SALT];
        getrandom::fill(&mut salt).map_err(io::Error::other)?;
        Ok(Self {
            cipher,
            kind,
            key_id,
            salt,
        })
    }

    /// The header at the start of `bytes`, or `None` for a file that is not sealed.
    ///
    /// # Errors
    ///
    /// A sealed file of a newer format, or one cut inside its header.
    pub fn read(bytes: &[u8]) -> io::Result<Option<Self>> {
        let (name, version) = MAGIC.split_at(MAGIC.len() - 1);
        if !bytes.starts_with(name) {
            return Ok(None);
        }
        let header = bytes
            .first_chunk::<HEADER>()
            .ok_or_else(|| damaged("it ends inside its header"))?;
        let cipher = match header[8] {
            1 => Some(Cipher::Aes256Gcm),
            2 => Some(Cipher::ChaCha20Poly1305),
            _ => None,
        };
        let kind = match header[9] {
            1 => Some(Kind::File),
            2 => Some(Kind::Log),
            _ => None,
        };
        let (Some(cipher), Some(kind), [0, 0], true) =
            (cipher, kind, &header[10..12], header[7] == version[0])
        else {
            return Err(damaged("this release does not know its format"));
        };
        let mut key_id = [0; 4];
        key_id.copy_from_slice(&header[12..SALT]);
        let mut salt = [0; HEADER - SALT];
        salt.copy_from_slice(&header[SALT..]);
        Ok(Some(Self {
            cipher,
            kind,
            key_id: u32::from_le_bytes(key_id),
            salt,
        }))
    }

    #[must_use]
    pub fn to_bytes(&self) -> [u8; HEADER] {
        let mut bytes = [0; HEADER];
        bytes[..8].copy_from_slice(MAGIC);
        bytes[8] = self.cipher as u8;
        bytes[9] = self.kind as u8;
        bytes[12..SALT].copy_from_slice(&self.key_id.to_le_bytes());
        bytes[SALT..].copy_from_slice(&self.salt);
        bytes
    }
}

/// The key of one file.
pub struct FileKey(LessSafeKey);

impl FileKey {
    /// The key of the file with `header`, from the data key.
    pub(super) fn derive(data_key: &hkdf::Prk, header: &Header) -> io::Result<Self> {
        let bytes = header.to_bytes();
        // Everything the header says goes into the key, so a changed header opens nothing.
        let info = [bytes.as_slice()];
        let key = data_key
            .expand(&info, header.cipher.algorithm())
            .map_err(|_| io::Error::other("cannot derive a file's key"))?;
        Ok(Self(LessSafeKey::new(UnboundKey::from(key))))
    }

    /// Encrypts `buffer[from..]` in place and adds its tag. `nonce` must be new for this file.
    ///
    /// # Errors
    ///
    /// The content is longer than the cipher can take.
    pub fn seal(&self, nonce: [u8; 12], buffer: &mut Vec<u8>, from: usize) -> io::Result<()> {
        let tag = self
            .0
            .seal_in_place_separate_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::empty(),
                &mut buffer[from..],
            )
            .map_err(|_| io::Error::other("cannot encrypt"))?;
        buffer.extend_from_slice(tag.as_ref());
        Ok(())
    }

    /// Decrypts `buffer[from..]` in place and cuts its tag off; `None` when it is not what was sealed.
    pub fn open(&self, nonce: [u8; 12], buffer: &mut Vec<u8>, from: usize) -> Option<()> {
        let len = self
            .0
            .open_in_place(
                Nonce::assume_unique_for_key(nonce),
                Aad::empty(),
                &mut buffer[from..],
            )
            .ok()?
            .len();
        buffer.truncate(from + len);
        Some(())
    }
}

/// The nonce of chunk `index`.
fn nonce(index: u64, last: bool) -> [u8; 12] {
    let mut nonce = [0; 12];
    nonce[..8].copy_from_slice(&index.to_le_bytes());
    nonce[11] = u8::from(last);
    nonce
}

/// The bytes of content in a sealed file of `sealed` bytes, header included.
///
/// # Errors
///
/// No sealed file has this size: it was cut.
pub fn content_len(sealed: u64) -> io::Result<u64> {
    let (header, chunk, tag) = (HEADER as u64, SEALED_CHUNK as u64, TAG as u64);
    let body = sealed
        .checked_sub(header)
        .ok_or_else(|| damaged("it ends inside its header"))?;
    let chunks = body.div_ceil(chunk).max(1);
    // The last chunk holds something, unless it is the only one.
    let last = body - (chunks - 1) * chunk;
    if last < tag || (last == tag && chunks > 1) {
        return Err(damaged("it was cut"));
    }
    Ok(body - chunks * tag)
}

/// Decrypts chunks `first..=last` of a file whose content is `len` bytes long. `sealed` holds exactly those chunks.
///
/// # Errors
///
/// A chunk is not what was written there.
pub fn open_chunks(key: &FileKey, sealed: &[u8], first: u64, len: u64) -> io::Result<Vec<u8>> {
    let end = len.div_ceil(CHUNK as u64).max(1) - 1;
    let mut content = Vec::with_capacity(sealed.len());
    let mut chunks = sealed.chunks(SEALED_CHUNK);
    for index in first.. {
        let Some(chunk) = chunks.next() else { break };
        let from = content.len();
        content.extend_from_slice(chunk);
        key.open(nonce(index, index == end), &mut content, from)
            .ok_or_else(|| damaged(&format!("chunk {index} is not what was written")))?;
    }
    Ok(content)
}

/// Seals what is written to it into `out`. Without [`Sealer::finish`] the file is incomplete, and does not open.
pub struct Sealer<W> {
    out: W,
    key: FileKey,
    /// The chunk being filled.
    chunk: Vec<u8>,
    index: u64,
}

impl<W: Write> Sealer<W> {
    /// Writes `header`, whose key is `key`, and seals what follows.
    ///
    /// # Errors
    ///
    /// `out` fails.
    pub fn new(mut out: W, header: &Header, key: FileKey) -> io::Result<Self> {
        out.write_all(&header.to_bytes())?;
        Ok(Self {
            out,
            key,
            chunk: Vec::with_capacity(SEALED_CHUNK),
            index: 0,
        })
    }

    fn write_chunk(&mut self, last: bool) -> io::Result<()> {
        self.key.seal(nonce(self.index, last), &mut self.chunk, 0)?;
        self.out.write_all(&self.chunk)?;
        self.chunk.clear();
        self.index += 1;
        Ok(())
    }

    /// Writes the last chunk. Call it once, after the last write.
    ///
    /// # Errors
    ///
    /// `out` fails.
    pub fn finish(&mut self) -> io::Result<&mut W> {
        self.write_chunk(true)?;
        Ok(&mut self.out)
    }
}

impl<W: Write> Write for Sealer<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        // A full chunk waits for more content, because the last chunk is sealed as such.
        if self.chunk.len() == CHUNK && !bytes.is_empty() {
            self.write_chunk(false)?;
        }
        let taken = bytes.len().min(CHUNK - self.chunk.len());
        self.chunk.extend_from_slice(&bytes[..taken]);
        Ok(taken)
    }

    /// Passes on what is sealed; a chunk that is not full yet stays here.
    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

/// The error for a sealed file that cannot be opened.
pub(crate) fn damaged(reason: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("an encrypted file is damaged: {reason}"),
    )
}

#[cfg(test)]
mod tests;
