use std::{sync::Arc, time::Instant};

use super::Paced;
use crate::{
    pace::Pace,
    snapshot::store::{FsStore, Store},
};

#[test]
fn it_is_the_store_it_slows_down() {
    let dir = tempfile::tempdir().unwrap();
    let files: Arc<dyn Store> = Arc::new(FsStore::new(dir.path()));
    let paced = Paced::writes(Arc::clone(&files), Arc::default(), 0);
    assert_eq!(paced.location(), files.location());
    paced.write("a/b", b"text").unwrap();
    paced.write("a/c", b"text").unwrap();
    assert_eq!(files.read("a/b").unwrap().unwrap(), b"text");
    assert_eq!(paced.read("a/b").unwrap().unwrap(), b"text");
    assert_eq!(paced.read("a/x").unwrap(), None);
    assert!(paced.touch("a/b").unwrap());
    assert!(!paced.touch("a/x").unwrap());
    assert_eq!(paced.size("a/b").unwrap(), Some(4));
    assert_eq!(paced.list("a").unwrap().len(), 2);
    assert_eq!(paced.children("").unwrap(), ["a"]);
    let id = paced.chunk_id(b"text").unwrap();
    assert_eq!(id, files.chunk_id(b"text").unwrap());
    assert!(paced.is_chunk(&id, b"text").unwrap());
    assert!(!paced.is_chunk(&id, b"other").unwrap());
    paced.remove("a/b").unwrap();
    assert_eq!(files.size("a/b").unwrap(), None);
    paced.remove_all("a").unwrap();
    assert!(files.list("a").unwrap().is_empty());
}

#[test]
fn it_says_how_large_a_chunk_may_be() {
    let dir = tempfile::tempdir().unwrap();
    let files: Arc<dyn Store> = Arc::new(FsStore::new(dir.path()));
    assert_eq!(files.chunk_bytes(), usize::MAX);
    let paced: Arc<dyn Store> = Arc::new(Paced::writes(files, Arc::default(), 0).with_chunks_of(7));
    assert_eq!(paced.chunk_bytes(), 7);
}

#[test]
fn one_way_waits_and_the_other_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let files: Arc<dyn Store> = Arc::new(FsStore::new(dir.path()));
    let pace = Arc::new(Pace::default());
    let writer = Paced::writes(Arc::clone(&files), Arc::clone(&pace), 1_000);
    let started = Instant::now();
    writer.write("a", &[0; 200]).unwrap();
    assert_eq!(writer.read("a").unwrap().unwrap().len(), 200);
    // The write gave its time away: whatever comes next at this pace waits for it.
    Paced::reads(files, pace, 1_000_000).read("a").unwrap();
    assert!(started.elapsed().as_millis() >= 200);
}
