//! Sealing the files a directory already holds (ADR 0160), when encryption is turned on for a node that has data, and
//! opening them again when it is turned off. Each
//! file is replaced whole by its copy, and a file is read by how it starts, so a stop in between leaves nothing
//! unreadable and the next start goes on.

use std::{
    collections::HashSet,
    ffi::OsStr,
    fs::{self, File},
    io::{self, Read, Write as _},
    path::{Path, PathBuf},
};

use super::{
    Vault,
    format::{
        CHUNK, HEADER, Header, Kind, SEALED_CHUNK, Sealer, content_len, damaged, open_chunks,
    },
};
use crate::{atomic_file::sync_dir, wal};

/// How many chunks of a file are opened at once.
const AT_ONCE: usize = 256;

/// The files that stay plain: an older release reads its version in `node.json` and stops (ADR 0134), and
/// `encryption.json` holds the keys.
pub const PLAIN: &[&str] = &["node.json", super::keyring::FILE];

/// The directories Edgewit makes at the top of `data_dir`. Beside them it keeps `.json` files there, and nothing else.
const OWN: &[&str] = &[
    "_alerting",
    "_anomaly_detection",
    "_forecast",
    "_flow",
    "_ml",
    "_notifications",
    "_search_relevance",
    "_security",
    "_transform",
    "async_searches",
    "cluster",
    "import",
    "indices",
    "searchable",
];

/// The end of the name of a sealed copy that has not replaced its file yet.
const COPY: &str = ".sealing";

/// Whether the entry at the top of `data_dir` is one Edgewit made. What people keep there, such as a certificate, and
/// the `lost+found` of a disk are not.
fn is_own(path: &Path, is_dir: bool) -> bool {
    let Some(name) = path.file_name().and_then(OsStr::to_str) else {
        return false;
    };
    if is_dir {
        return OWN.contains(&name);
    }
    // Also `a.json.tmp`, which a crash leaves behind.
    name.split('.').skip(1).any(|part| part == "json")
}

/// What the top of `dir` holds that Edgewit did not make, and so does not seal, by name.
///
/// # Errors
///
/// `dir` cannot be read.
pub fn foreign(dir: &Path, except: &[PathBuf]) -> io::Result<Vec<String>> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if !except.contains(&path) && !is_own(&path, path.is_dir()) {
            found.extend(path.file_name().map(|name| name.display().to_string()));
        }
    }
    found.sort();
    Ok(found)
}

/// Calls `visit` once with every file under `dir`, which has no links in its path, that is to be sealed: not those in
/// `except`, none that Edgewit did not make, and no empty ones, such as tantivy's locks. A link, such as from `indices` to
/// another disk, stands for what it names: Edgewit writes there too.
fn walk(
    dir: &Path,
    except: &[PathBuf],
    visit: &mut impl FnMut(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let mut pending = vec![dir.to_owned()];
    let mut seen = HashSet::new();
    while let Some(at) = pending.pop() {
        for entry in fs::read_dir(&at)? {
            let entry = entry?;
            let named = entry.path();
            let path = if entry.file_type()?.is_symlink() {
                match named.canonicalize() {
                    Ok(path) => path,
                    // It leads nowhere.
                    Err(err) if err.kind() == io::ErrorKind::NotFound => continue,
                    Err(err) => return Err(err),
                }
            } else {
                named.clone()
            };
            if except.contains(&named) || except.iter().any(|dir| path.starts_with(dir)) {
                continue;
            }
            let metadata = fs::symlink_metadata(&path)?;
            let keeps = at == dir
                && (PLAIN.iter().any(|name| named.ends_with(name))
                    || !is_own(&named, metadata.is_dir()));
            if keeps || !seen.insert(path.clone()) {
                continue;
            }
            if metadata.is_dir() {
                pending.push(path);
            } else if metadata.is_file() && metadata.len() > 0 {
                visit(&path)?;
            }
        }
    }
    Ok(())
}

/// Whether the file at `path` is sealed.
fn is_sealed(path: &Path) -> io::Result<bool> {
    let mut start = Vec::with_capacity(HEADER);
    File::open(path)?
        .take(HEADER as u64)
        .read_to_end(&mut start)?;
    Header::read(&start)
        .map(|header| header.is_some())
        .map_err(|err| io::Error::new(err.kind(), format!("{}: {err}", path.display())))
}

/// Whether nothing refers to the file at `path`, which a crash may have left half written: the copy of a file that was
/// about to be replaced, or a segment that the tantivy index beside it does not name.
fn is_leftover(path: &Path, vault: &Vault) -> bool {
    let ends = |end| path.extension() == Some(OsStr::new(end));
    if ends("tmp") || ends("new") {
        return true;
    }
    let segment = path.file_stem().and_then(OsStr::to_str);
    let index = fs::read(path.with_file_name("meta.json"))
        .and_then(|bytes| super::content(Some(vault), bytes));
    let (Some(segment), Ok(index)) = (segment, index) else {
        return false;
    };
    // It writes the ids of its segments with dashes, and names the files without.
    let index = String::from_utf8_lossy(&index).replace('-', "");
    segment.len() == 32
        && segment.bytes().all(|byte| byte.is_ascii_hexdigit())
        && !index.contains(segment)
}

/// A file under `dir` that is sealed already, if there is one.
///
/// # Errors
///
/// A file cannot be read.
pub fn find_sealed(dir: &Path, except: &[PathBuf]) -> io::Result<Option<PathBuf>> {
    let mut found = None;
    walk(dir, except, &mut |path| {
        if found.is_none() && is_sealed(path)? {
            found = Some(path.to_owned());
        }
        Ok(())
    })?;
    Ok(found)
}

/// Seals every plain file under `dir` with `vault`. Returns how many.
///
/// # Errors
///
/// A file cannot be read or written, such as on a full disk: the largest file needs its size once more.
pub fn seal_all(dir: &Path, except: &[PathBuf], vault: &Vault) -> io::Result<u64> {
    replace_all(dir, except, vault, false, |plain, _, out| {
        let (header, key) = vault.create(Kind::File)?;
        let mut sealer = Sealer::new(out, &header, key)?;
        io::copy(plain, &mut sealer)?;
        sealer.finish().map(|_| ())
    })
}

/// Opens every file under `dir` that is sealed with `vault`, the opposite of [`seal_all`]. Returns how many.
///
/// # Errors
///
/// Those of [`seal_all`], or a file is damaged.
pub fn open_all(dir: &Path, except: &[PathBuf], vault: &Vault) -> io::Result<u64> {
    replace_all(dir, except, vault, true, |sealed, path, out| {
        let mut bytes = Vec::new();
        Read::by_ref(sealed)
            .take(HEADER as u64)
            .read_to_end(&mut bytes)?;
        let header = Header::read(&bytes)?.ok_or_else(|| damaged("its header changed"))?;
        if header.kind == Kind::Log {
            sealed.read_to_end(&mut bytes)?;
            return out.write_all(&wal::sealed::unseal(path, vault, &header, &bytes)?);
        }
        let key = vault.open(&header)?;
        let len = content_len(sealed.metadata()?.len())?;
        for first in (0..=len / CHUNK as u64).step_by(AT_ONCE) {
            bytes.clear();
            let part = (AT_ONCE * SEALED_CHUNK) as u64;
            Read::by_ref(sealed).take(part).read_to_end(&mut bytes)?;
            out.write_all(&open_chunks(&key, &bytes, first, len)?)?;
        }
        Ok(())
    })
}

/// Replaces every file under `dir` that is sealed, or every one that is not, with what `write` makes of it: from the open
/// file, its path and the new one. Removes what cannot be read when nothing refers to it. Returns how many it replaced.
fn replace_all(
    dir: &Path,
    except: &[PathBuf],
    vault: &Vault,
    sealed: bool,
    write: impl Fn(&mut File, &Path, &mut dyn io::Write) -> io::Result<()>,
) -> io::Result<u64> {
    let forgive = |path: &Path, err: io::Error| {
        if err.kind() != io::ErrorKind::InvalidData || !is_leftover(path, vault) {
            return Err(err);
        }
        tracing::warn!("removed {}, which a crash left: {err}", path.display());
        fs::remove_file(path)
    };
    let mut found = Vec::new();
    walk(dir, except, &mut |path| {
        if path
            .as_os_str()
            .as_encoded_bytes()
            .ends_with(COPY.as_bytes())
        {
            // The copy of a conversion that was stopped.
            return fs::remove_file(path);
        }
        match is_sealed(path) {
            Ok(is) if is == sealed => found.push(path.to_owned()),
            Ok(_) => {}
            Err(err) => forgive(path, err)?,
        }
        Ok(())
    })?;
    let mut replaced = 0;
    for path in &found {
        match replace(path, &write) {
            Ok(()) => replaced += 1,
            Err(err) => {
                fs::remove_file(copy_of(path)).ok();
                let named = io::Error::new(err.kind(), format!("{}: {err}", path.display()));
                forgive(path, named)?;
            }
        }
    }
    Ok(replaced)
}

/// Where the file that is to replace the one at `path` is written.
fn copy_of(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(COPY);
    PathBuf::from(name)
}

/// Replaces the file at `path` with what `write` makes of it.
fn replace(
    path: &Path,
    write: impl Fn(&mut File, &Path, &mut dyn io::Write) -> io::Result<()>,
) -> io::Result<()> {
    let copy = copy_of(path);
    let mut file = File::open(path)?;
    let mut out = io::BufWriter::new(File::create(&copy)?);
    fs::set_permissions(&copy, file.metadata()?.permissions())?;
    write(&mut file, path, &mut out)?;
    out.flush()?;
    out.get_ref().sync_all()?;
    fs::rename(&copy, path)?;
    path.parent().map_or(Ok(()), sync_dir)
}

#[cfg(test)]
mod tests;
