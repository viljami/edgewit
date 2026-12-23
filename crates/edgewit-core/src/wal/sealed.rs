//! Encrypted segments of the write-ahead log (ADR 0160): a header (`crate::vault::format`), then one frame for each
//! append: [`MARK`], `len(sealed): u32 LE`, `counter: u64 LE`, then the append's records, as a plain segment holds
//! them, encrypted. The counter is the nonce. It goes up for an append that failed too, because what was written of
//! that one may still be on the disk.

use std::{fs::File, io, path::Path};

use super::{Record, cut_tail, damaged, decode};
use crate::vault::{
    self, Vault,
    format::{FileKey, HEADER, Header, Kind},
};

/// How a frame starts, so that one behind damaged bytes is found.
const MARK: &[u8; 4] = b"\xffEWA";
/// The bytes of a frame before what is encrypted.
const FRAME: usize = 16;

/// What the current segment is encrypted with.
pub(super) struct Log {
    header: Header,
    key: FileKey,
    /// The number of the next append.
    counter: u64,
}

impl Log {
    /// For a new segment.
    pub(super) fn new(vault: &Vault) -> io::Result<Self> {
        let (header, key) = vault.create(Kind::Log)?;
        Ok(Self {
            header,
            key,
            counter: 0,
        })
    }

    /// `records` as the segment holds them; with its header when they are its `first`. A segment without records stays
    /// empty, as a plain one.
    pub(super) fn append(&mut self, records: &[u8], first: bool) -> io::Result<Vec<u8>> {
        let mut out = Vec::with_capacity(HEADER + FRAME + records.len() + 16);
        if first {
            out.extend_from_slice(&self.header.to_bytes());
        }
        let len = u32::try_from(records.len() + 16).map_err(io::Error::other)?;
        out.extend_from_slice(MARK);
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&self.counter.to_le_bytes());
        let from = out.len();
        out.extend_from_slice(records);
        self.key.seal(nonce(self.counter), &mut out, from)?;
        self.counter += 1;
        Ok(out)
    }
}

/// Never shows the key.
impl std::fmt::Debug for Log {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Log")
            .field("counter", &self.counter)
            .finish_non_exhaustive()
    }
}

fn nonce(counter: u64) -> [u8; 12] {
    let mut nonce = [0; 12];
    nonce[..8].copy_from_slice(&counter.to_le_bytes());
    nonce
}

/// Whether a segment of `bytes` is encrypted: with a `vault` each is, also when the damage is in how it starts. One cut
/// inside its header holds no append, and is a torn plain one.
pub(super) fn is_sealed(bytes: &[u8], vault: Option<&Vault>) -> bool {
    bytes.len() >= HEADER && (vault.is_some() || !matches!(Header::read(bytes), Ok(None)))
}

/// Reads an encrypted segment into `records` and returns the length kept, as [`super::read_segment`] does.
pub(super) fn read(
    path: &Path,
    vault: Option<&Vault>,
    file: &File,
    bytes: Vec<u8>,
    records: &mut Vec<Record>,
) -> io::Result<u64> {
    let named = |err: io::Error| io::Error::new(err.kind(), format!("{}: {err}", path.display()));
    let header = Header::read(&bytes).map_err(named)?;
    let mut offset = 0;
    match (&header, vault) {
        (Some(header), Some(vault)) if header.kind == Kind::Log => {
            let key = vault.open(header).map_err(named)?;
            offset = frames(&key, &bytes, |plain| read_records(plain, records))?;
        }
        (Some(_), _) => return read_converted(vault, bytes, records).map_err(named),
        (None, _) => {}
    }
    if offset < bytes.len() {
        check_tail(path, &bytes, offset)?;
        cut_tail(path, file, offset, bytes.len())?;
    }
    Ok(offset as u64)
}

/// The encrypted segment at `path` as a plain one, without its torn tail if it has one. `bytes` is its content, which
/// starts with `header`.
///
/// # Errors
///
/// It is damaged before an acknowledged append, or `vault` has no key for it.
pub(crate) fn unseal(
    path: &Path,
    vault: &Vault,
    header: &Header,
    bytes: &[u8],
) -> io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(bytes.len());
    let offset = frames(&vault.open(header)?, bytes, |plain| {
        out.extend_from_slice(plain);
        Ok(())
    })?;
    check_tail(path, bytes, offset)?;
    Ok(out)
}

/// Calls `each` with the records of each append in `bytes`. Returns where the last whole one ends.
fn frames(
    key: &FileKey,
    bytes: &[u8],
    mut each: impl FnMut(&[u8]) -> io::Result<()>,
) -> io::Result<usize> {
    let mut offset = HEADER;
    while let Some((plain, len)) = frame(key, &bytes[offset..]) {
        each(&plain)?;
        offset += len;
    }
    Ok(offset)
}

/// Fails when an append stands behind the one at `offset`, which cannot be read: that one was acknowledged.
fn check_tail(path: &Path, bytes: &[u8], offset: usize) -> io::Result<()> {
    // The first append wrote the header too. Whether one opens does not matter: behind a damaged header none does.
    let later = (offset.max(HEADER) + 1..bytes.len()).find(|&at| framed(&bytes[at..]).is_some());
    later.map_or(Ok(()), |later| Err(damaged(path, offset, later)))
}

/// Reads a plain segment that was encrypted whole when encryption was turned on. Its torn tail, if it has one, stays:
/// the segment goes away with the commit that ends its replay.
fn read_converted(
    vault: Option<&Vault>,
    bytes: Vec<u8>,
    records: &mut Vec<Record>,
) -> io::Result<u64> {
    let len = bytes.len() as u64;
    let plain = vault::content(vault, bytes)?;
    read_records(&plain, records).map(|()| len)
}

/// Reads the whole records `plain` starts with.
fn read_records(plain: &[u8], records: &mut Vec<Record>) -> io::Result<()> {
    let mut offset = 0;
    while let Some((record, len)) = decode(&plain[offset..])? {
        records.push(record);
        offset += len;
    }
    Ok(())
}

/// The records of the frame at the start of `bytes` and its length, or `None` when no whole frame is there.
fn frame(key: &FileKey, bytes: &[u8]) -> Option<(Vec<u8>, usize)> {
    let (counter, sealed) = framed(bytes)?;
    let mut plain = sealed.to_vec();
    key.open(nonce(counter), &mut plain, 0)?;
    Some((plain, FRAME + sealed.len()))
}

/// The counter and the encrypted records of what looks like a whole frame at the start of `bytes`.
fn framed(bytes: &[u8]) -> Option<(u64, &[u8])> {
    let (start, rest) = bytes.split_first_chunk::<FRAME>()?;
    if !start.starts_with(MARK) {
        return None;
    }
    let mut counter = [0; 8];
    counter.copy_from_slice(&start[8..]);
    let sealed = rest.get(..super::u32_le(&start[4..8]) as usize)?;
    Some((u64::from_le_bytes(counter), sealed))
}

#[cfg(test)]
mod tests;
