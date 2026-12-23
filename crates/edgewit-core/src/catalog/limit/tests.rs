use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

use tempfile::TempDir;

use crate::{
    catalog::{Catalog, IndexMeta},
    error::{ErrorKind, IndexError},
};

/// An index of `shards` shards and `replicas` replicas.
fn index(name: &str, shards: u32, replicas: u32) -> IndexMeta {
    let mut meta = IndexMeta::new(name).unwrap();
    meta.settings.number_of_shards = shards;
    meta.settings.number_of_replicas = replicas;
    meta
}

/// A catalog whose limit is the number, which the test can change.
fn limited(most: u64) -> (Catalog, Arc<AtomicU64>, TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path()).unwrap();
    let limit = Arc::new(AtomicU64::new(most));
    let read = Arc::clone(&limit);
    catalog.limit_shards(move || read.load(Ordering::Relaxed));
    (catalog, limit, dir)
}

fn refusal(added: u64, before: u64, most: u64) -> IndexError {
    IndexError::of(
        ErrorKind::ValidationException,
        format!(
            "Validation Failed: 1: this action would add [{added}] total LOCAL_ONLY shards, but this cluster currently \
             has [{before}]/[{most}] maximum LOCAL_ONLY shards open;"
        ),
    )
}

#[test]
fn an_index_past_the_limit_is_not_created() {
    let (catalog, _, _dir) = limited(6);
    catalog.create(index("a", 2, 1)).unwrap();
    assert_eq!(catalog.create(index("b", 3, 0)), Err(refusal(3, 4, 6)));
    assert!(!catalog.contains("b"));
    catalog.create(index("c", 1, 1)).unwrap();
}

#[test]
fn more_replicas_count_and_fewer_always_pass() {
    let (catalog, limit, _dir) = limited(4);
    catalog.create(index("a", 2, 0)).unwrap();
    let replicas = |count| {
        catalog.update_resolved("a", None, |meta| {
            meta.settings.number_of_replicas = count;
            Ok(())
        })
    };
    assert_eq!(replicas(2), Err(refusal(4, 2, 4)));
    replicas(1).unwrap();
    limit.store(1, Ordering::Relaxed);
    replicas(0).unwrap();
}

#[test]
fn a_closed_index_counts_once_it_is_opened() {
    let (catalog, _, _dir) = limited(3);
    let closed = |closed| {
        catalog.update_resolved("a", None, move |meta| {
            meta.closed = closed;
            Ok(())
        })
    };
    catalog.create(index("a", 2, 0)).unwrap();
    closed(true).unwrap();
    catalog.create(index("b", 2, 0)).unwrap();
    assert_eq!(closed(false), Err(refusal(2, 2, 3)));
}

#[test]
fn a_catalog_without_a_limit_takes_any_number() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path()).unwrap();
    catalog.create(index("a", 1000, 9)).unwrap();
}
