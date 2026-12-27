//! Reads a file out of a zip archive as it comes over the network, from its beginning to its end. So the archive, which can
//! have hundreds of megabytes, is neither kept in memory nor on the disk.
//! <https://pkware.cachefly.net/webdocs/casestudies/APPNOTE.TXT>

use std::io::{self, BufRead, Read};

use flate2::bufread::DeflateDecoder;

/// What the header of a file begins with.
const FILE: [u8; 4] = *b"PK\x03\x04";

/// What the sizes that come after a file can begin with.
const SIZES: [u8; 4] = *b"PK\x07\x08";

/// The flags of a header: the file is encrypted, and its sizes come after it.
const IS_ENCRYPTED: u16 = 1;
const SIZES_FOLLOW: u16 = 1 << 3;

/// How a file is packed.
const STORED: u16 = 0;
const DEFLATED: u16 = 8;

/// The size that says that the real one, of eight bytes, is among the additional fields.
const IS_LARGE: u32 = u32::MAX;
/// The additional field that has it.
const LARGE_SIZES: u16 = 1;

/// The header of a file.
struct Header {
    flags: u16,
    method: u16,
    /// How many bytes the file has in the archive, when its header says so.
    packed: u64,
    /// Whether sizes that follow the file have eight bytes each.
    is_large: bool,
    name: Vec<u8>,
}

fn wrong(why: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.into())
}

fn bytes<const N: usize>(archive: &mut impl Read) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    archive.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn short(archive: &mut impl Read) -> io::Result<u16> {
    bytes(archive).map(u16::from_le_bytes)
}

fn long(archive: &mut impl Read) -> io::Result<u32> {
    bytes(archive).map(u32::from_le_bytes)
}

fn skip(archive: &mut impl Read, count: u64) -> io::Result<()> {
    let skipped = io::copy(&mut archive.take(count), &mut io::sink())?;
    if skipped == count {
        return Ok(());
    }
    Err(io::ErrorKind::UnexpectedEof.into())
}

/// The packed size in the additional fields `extra`, after the unpacked one.
fn large(mut extra: &[u8]) -> io::Result<Option<u64>> {
    while !extra.is_empty() {
        let (id, size) = (short(&mut extra)?, short(&mut extra)?);
        let (mut field, rest) = extra
            .split_at_checked(size.into())
            .ok_or_else(|| wrong("the archive is damaged"))?;
        if id == LARGE_SIZES {
            skip(&mut field, 8)?;
            return bytes(&mut field).map(|size| Some(u64::from_le_bytes(size)));
        }
        extra = rest;
    }
    Ok(None)
}

impl Header {
    /// The header that comes next; `None` after the last file.
    fn read(archive: &mut impl Read) -> io::Result<Option<Self>> {
        if bytes(archive)? != FILE {
            return Ok(None);
        }
        // The version that is needed.
        skip(archive, 2)?;
        let (flags, method) = (short(archive)?, short(archive)?);
        // The time, the date and the checksum.
        skip(archive, 8)?;
        let packed = long(archive)?;
        // The unpacked size.
        skip(archive, 4)?;
        let (name, extra) = (short(archive)?, short(archive)?);
        let mut read = |count: u16| {
            let mut bytes = vec![0; count.into()];
            archive.read_exact(&mut bytes).map(|()| bytes)
        };
        let (name, extra) = (read(name)?, read(extra)?);
        let large = large(&extra)?;
        Ok(Some(Self {
            flags,
            method,
            packed: large
                .filter(|_| packed == IS_LARGE)
                .unwrap_or(packed.into()),
            is_large: large.is_some(),
            name,
        }))
    }

    fn has(&self, flag: u16) -> bool {
        self.flags & flag != 0
    }

    /// The content of the file, which comes next in `archive`.
    fn content<'a>(&self, archive: impl BufRead + 'a) -> io::Result<Box<dyn Read + 'a>> {
        let is_known = !self.has(SIZES_FOLLOW);
        match self.method {
            _ if self.has(IS_ENCRYPTED) => Err(wrong("the archive is encrypted")),
            // It ends itself, and nothing after its end is read.
            DEFLATED => Ok(Box::new(DeflateDecoder::new(archive))),
            STORED if is_known => Ok(Box::new(archive.take(self.packed))),
            STORED => Err(wrong("the archive does not say how long a file is")),
            method => Err(wrong(format!(
                "the archive has files packed with method {method}"
            ))),
        }
    }

    /// Goes past the sizes that come after the file.
    fn end(&self, archive: &mut impl Read) -> io::Result<()> {
        if !self.has(SIZES_FOLLOW) {
            return Ok(());
        }
        // The checksum, which the mark can come before.
        if bytes(archive)? == SIZES {
            skip(archive, 4)?;
        }
        skip(archive, if self.is_large { 16 } else { 8 })
    }
}

/// The content of the file `name` in `archive`, in any case of its letters; `None` when it is not there.
///
/// # Errors
///
/// The archive cannot be read.
pub(crate) fn find<'a>(
    mut archive: impl BufRead + 'a,
    name: &str,
) -> io::Result<Option<Box<dyn Read + 'a>>> {
    while let Some(header) = Header::read(&mut archive)? {
        if header.name.eq_ignore_ascii_case(name.as_bytes()) {
            return header.content(archive).map(Some);
        }
        io::copy(&mut header.content(&mut archive)?, &mut io::sink())?;
        header.end(&mut archive)?;
    }
    Ok(None)
}

#[cfg(test)]
mod tests;
