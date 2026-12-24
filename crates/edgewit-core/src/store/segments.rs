//! Segment replication (ADR 0100): a primary's last commit as its files, and a replica that takes them. Segment files
//! never change once written, so a replica copies only the ones it lacks, then the commit's `meta.json`. The files of
//! deletes of another primary may have the names of its own: they wait beside those until the commit is installed.

use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use tantivy::{
    HasLen as _,
    directory::{Directory, WritePtr},
};

use super::{Payload, Store};

/// The file that names a commit's segments.
const META: &str = "meta.json";

/// The name `name` waits under while the last commit has a file of that name.
fn staged(name: &str) -> PathBuf {
    PathBuf::from(format!("{name}.new"))
}

/// A commit as a replica copies it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitPoint {
    /// The next `_seq_no` the commit records: it holds every operation below.
    pub seq_no: u64,
    /// The commit's `meta.json`.
    pub meta: String,
    /// The commit's segment files, by name, with their sizes.
    pub files: Vec<(String, u64)>,
}

impl Store {
    /// The last commit as its files.
    ///
    /// # Errors
    ///
    /// A file of the commit cannot be read.
    pub fn commit_point(&self) -> io::Result<CommitPoint> {
        let directory = self.index.directory();
        let meta = directory
            .atomic_read(Path::new(META))
            .map_err(io::Error::other)?;
        let mut files = Vec::new();
        for path in self.segment_files()? {
            let size = directory.open_read(&path).map_err(io::Error::other)?.len();
            files.push((path.to_string_lossy().into_owned(), size as u64));
        }
        files.sort();
        Ok(CommitPoint {
            seq_no: self.committed,
            meta: String::from_utf8(meta).map_err(io::Error::other)?,
            files,
        })
    }

    /// `len` bytes from `offset` of segment file `name` of the last commit.
    ///
    /// # Errors
    ///
    /// The last commit has no such file (it was merged away since), or it cannot be read.
    pub fn read_segment_file(&self, name: &str, offset: u64, len: u64) -> io::Result<Vec<u8>> {
        let path = PathBuf::from(name);
        if !self.segment_files()?.contains(&path) {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("[{name}] is not a file of the last commit"),
            ));
        }
        let file = self
            .index
            .directory()
            .open_read(&path)
            .map_err(io::Error::other)?;
        let start = usize::try_from(offset)
            .map_err(io::Error::other)?
            .min(file.len());
        let end = start
            .saturating_add(usize::try_from(len).map_err(io::Error::other)?)
            .min(file.len());
        Ok(file.read_bytes_slice(start..end)?.as_slice().to_vec())
    }

    /// The files of `point` this index lacks, or holds with another size. Begins a copy of `point`: what an earlier copy
    /// brought and did not install is not taken.
    pub fn missing_files(&mut self, point: &CommitPoint) -> Vec<String> {
        self.staged.clear();
        let directory = self.index.directory();
        point
            .files
            .iter()
            .filter(|(name, size)| {
                directory
                    .open_read(Path::new(name))
                    .map_or(true, |file| file.len() as u64 != *size)
            })
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// A new segment file `name`, which the index's directory keeps track of, to copy a primary's into. Tell
    /// [`Store::copied`] once it is whole. A file of that name that is here already stays as it is until
    /// [`Store::install`], since the last commit may need it.
    ///
    /// # Errors
    ///
    /// `name` is not a plain file name, or the file cannot be created.
    pub fn create_segment_file(&self, name: &str) -> io::Result<WritePtr> {
        if name == META || !crate::name::is_plain_dir(name) {
            return Err(io::Error::other(format!("[{name}] is not a segment file")));
        }
        let directory = self.index.directory();
        let exists = |path: &Path| directory.exists(path).map_err(io::Error::other);
        let (path, new) = (PathBuf::from(name), staged(name));
        if exists(&new)? {
            directory.delete(&new).map_err(io::Error::other)?;
        }
        let path = if exists(&path)? { new } else { path };
        directory.open_write(&path).map_err(io::Error::other)
    }

    /// Segment file `name`, which [`Store::create_segment_file`] created, is whole.
    pub fn copied(&mut self, name: &str) {
        self.staged.insert(name.to_owned());
    }

    /// Puts the files of `point` that waited beside those of the last commit in their place.
    fn unstage(&mut self, point: &CommitPoint) -> io::Result<()> {
        let copied = std::mem::take(&mut self.staged);
        let Some(files) = &self.files else {
            return Ok(());
        };
        let directory = self.index.directory();
        for (name, _) in &point.files {
            let new = staged(name);
            if copied.contains(name) && directory.exists(&new).map_err(io::Error::other)? {
                files.replace(Path::new(name), &new)?;
            }
        }
        directory.sync_directory()
    }

    /// Makes `point`, whose files are all here, this index's last commit: searches see it, and the files no commit
    /// names any more are removed. Refused while this index has writes of its own since its last commit.
    ///
    /// # Errors
    ///
    /// This index has a writer, `point`'s payload cannot be read, or the files cannot be written or read.
    pub fn install(&mut self, point: &CommitPoint) -> io::Result<()> {
        if self.writer.is_some() {
            return Err(io::Error::other(
                "a copy with writes of its own cannot take a primary's segments",
            ));
        }
        let payload: Option<String> = serde_json::from_str::<serde_json::Value>(&point.meta)
            .map_err(io::Error::other)?
            .get("payload")
            .and_then(|payload| payload.as_str().map(str::to_owned));
        let committed = payload
            .map(|payload| serde_json::from_str::<Payload>(&payload).map(|p| p.next_seq_no))
            .transpose()
            .map_err(io::Error::other)?
            .unwrap_or(0);
        self.unstage(point)?;
        self.index
            .directory()
            .atomic_write(Path::new(META), point.meta.as_bytes())
            .map_err(io::Error::other)?;
        self.reader.reload().map_err(io::Error::other)?;
        self.committed = committed;
        let living = self.segment_files()?;
        let collected = self.index.directory_mut().garbage_collect(|| {
            let mut living = living;
            living.insert(PathBuf::from(META));
            living
        });
        if let Err(err) = collected {
            tracing::warn!("cannot remove the segments a replica no longer needs: {err}");
        }
        Ok(())
    }

    /// The files of the segments the last commit names.
    fn segment_files(&self) -> io::Result<HashSet<PathBuf>> {
        let directory = self.index.directory();
        Ok(self
            .index
            .load_metas()
            .map_err(io::Error::other)?
            .list_segment_files()
            .into_iter()
            .filter(|path| directory.exists(path).unwrap_or(false))
            .collect())
    }
}
