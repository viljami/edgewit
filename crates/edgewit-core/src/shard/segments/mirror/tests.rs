use std::{path::Path, sync::Arc};

use crate::{
    mapping::Mappings,
    remote::Segments,
    shard::{Change, Shard},
    snapshot::store::FsStore,
};

const MEMORY: usize = 15 << 20;

/// A repository, and a primary and a search copy of a shard.
struct Copies {
    dir: tempfile::TempDir,
    segments: Segments,
    primary: Shard,
    copy: Shard,
}

fn open(dir: &Path) -> Shard {
    Shard::open(dir, MEMORY, &Mappings::default()).unwrap()
}

impl Copies {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(FsStore::new(&dir.path().join("repo")));
        let copy = open(&dir.path().join("copy"));
        copy.follow(true).unwrap();
        Self {
            segments: Segments::new(store, "u", 0),
            primary: open(&dir.path().join("primary")),
            copy,
            dir,
        }
    }

    /// Uploads what the primary of `term` holds.
    fn upload(&self, term: u64) {
        self.primary.refresh().unwrap();
        self.segments.upload(&self.primary, term).unwrap();
    }

    fn found(&self) -> u64 {
        self.copy.searcher().num_docs()
    }
}

fn put(shard: &Shard, id: &str) {
    shard
        .write(id, |_| Ok(Change::Index("{}".to_owned())))
        .unwrap();
}

fn delete(shard: &Shard, id: &str) {
    shard.write(id, |_| Ok(Change::Delete)).unwrap();
}

#[test]
fn a_copy_takes_each_commit_in_the_repository() {
    let copies = Copies::new();
    assert_eq!(copies.copy.mirror(&copies.segments, None).unwrap(), None);
    put(&copies.primary, "a");
    put(&copies.primary, "b");
    copies.upload(1);
    let seen = copies.copy.mirror(&copies.segments, None).unwrap();
    assert_eq!((seen, copies.found()), (Some((1, 2)), 2));
    assert_eq!(copies.copy.mirror(&copies.segments, seen).unwrap(), seen);

    delete(&copies.primary, "a");
    copies.upload(1);
    assert_eq!(copies.found(), 2, "until it looks again");
    let seen = copies.copy.mirror(&copies.segments, seen).unwrap();
    assert_eq!((seen, copies.found()), (Some((1, 3)), 1));
}

/// A new primary starts from the repository, and may name other deletes by the name the last one gave its own.
#[test]
fn a_commit_of_another_term_brings_its_own_deletes() {
    let mut copies = Copies::new();
    for id in ["a", "b", "c"] {
        put(&copies.primary, id);
    }
    copies.upload(1);
    let held = copies.copy.mirror(&copies.segments, None).unwrap();
    // The first primary deletes one, the copy takes it, and the upload is not what the next primary starts from.
    let start = copies.dir.path().join("start");
    let point = copies.primary.commit_point().unwrap();
    let next = open(&start);
    next.follow(true).unwrap();
    for (name, _) in &point.files {
        let mut bytes = Some(copies.primary.read_segment_file(name, 0, u64::MAX).unwrap());
        next.copy_segment_file(name, || Ok(bytes.take())).unwrap();
    }
    next.install(&point, 2).unwrap();
    next.follow(false).unwrap();
    delete(&copies.primary, "a");
    copies.upload(1);
    let held = copies.copy.mirror(&copies.segments, held).unwrap();
    assert_eq!(ids(&copies.copy), ["b", "c"]);

    delete(&next, "b");
    copies.primary = next;
    copies.upload(2);
    let seen = copies.copy.mirror(&copies.segments, held).unwrap();
    assert_eq!(seen, Some((2, 4)));
    assert_eq!(ids(&copies.copy), ["a", "c"]);
}

/// A copy that comes back after a restart does not know which term its files are of.
#[test]
fn a_copy_that_returns_catches_up() {
    let mut copies = Copies::new();
    put(&copies.primary, "a");
    copies.upload(1);
    copies.copy.mirror(&copies.segments, None).unwrap();
    copies.copy = open(&copies.dir.path().join("other"));
    drop(std::mem::replace(
        &mut copies.copy,
        open(&copies.dir.path().join("copy")),
    ));
    assert_eq!(copies.found(), 1);
    put(&copies.primary, "b");
    copies.upload(1);
    let seen = copies.copy.mirror(&copies.segments, None).unwrap();
    assert_eq!((seen, copies.found()), (Some((1, 2)), 2));
}

/// The documents of `shard`, of `a`, `b` and `c`.
fn ids(shard: &Shard) -> Vec<&'static str> {
    ["a", "b", "c"]
        .into_iter()
        .filter(|id| shard.get(id).unwrap().is_some())
        .collect()
}
