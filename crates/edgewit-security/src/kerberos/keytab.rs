//! Keytabs: the files with the keys of a service, as MIT Kerberos writes them.
//! <https://web.mit.edu/kerberos/krb5-latest/doc/formats/keytab_file_format.html>

use super::{Name, crypto::Key};

/// One key of a service.
#[derive(Debug, Clone)]
pub struct Entry {
    pub service: Name,
    /// The version of the key.
    pub version: u32,
    /// The number of its encryption type.
    pub kind: i64,
    /// `None` for a type that is not supported.
    pub key: Option<Key>,
}

/// The keys in the keytab `bytes` that can be used. `None` for a file that is no keytab or is cut.
pub fn read(bytes: &[u8]) -> Option<Vec<Entry>> {
    let mut rest = Cursor(bytes.strip_prefix(&[5, 2])?);
    let mut entries = Vec::new();
    while !rest.0.is_empty() {
        let size = i32::from_be_bytes(rest.array()?);
        let content = rest.take(usize::try_from(size.unsigned_abs()).ok()?)?;
        // A negative size is that of a hole that a deleted key left.
        if size > 0 {
            entries.push(entry(Cursor(content))?);
        }
    }
    entries.retain(|entry| entry.key.is_some());
    Some(entries)
}

fn entry(mut content: Cursor<'_>) -> Option<Entry> {
    let parts = u16::from_be_bytes(content.array()?);
    let realm = content.text()?;
    let parts = (0..parts).map(|_| content.text()).collect::<Option<_>>()?;
    let _type_and_time: [u8; 8] = content.array()?;
    let [version] = content.array()?;
    let kind = i64::from(u16::from_be_bytes(content.array()?));
    let key = Key::new(kind, content.counted()?);
    // A version beyond one byte comes at the end.
    let long = content.array().map(u32::from_be_bytes);
    let version = long
        .filter(|version| *version != 0)
        .unwrap_or(version.into());
    Some(Entry {
        service: Name { realm, parts },
        version,
        kind,
        key,
    })
}

struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(taken)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    /// Bytes behind their number.
    fn counted(&mut self) -> Option<&'a [u8]> {
        let count = u16::from_be_bytes(self.array()?);
        self.take(count.into())
    }

    fn text(&mut self) -> Option<String> {
        String::from_utf8(self.counted()?.to_vec()).ok()
    }
}

#[cfg(test)]
mod tests;
