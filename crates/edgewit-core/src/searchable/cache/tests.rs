use std::{
    sync::{
        Barrier,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

use tempfile::TempDir;

use super::*;

/// Reads the part `key`, whose bytes are its key, and answers them.
fn read(cache: &Cache, key: &str) -> Vec<u8> {
    let part = cache.part(key, || Ok(key.as_bytes().to_vec())).unwrap();
    part.read_bytes(0..part.len()).unwrap().to_vec()
}

fn files(dir: &TempDir) -> usize {
    fs::read_dir(dir.path()).unwrap().count()
}

#[test]
fn a_part_is_read_from_its_repository_once() {
    let dir = TempDir::new().unwrap();
    let cache = Cache::open(dir.path(), 100).unwrap();
    assert_eq!(read(&cache, "one"), b"one");
    let again = cache.part("one", || Err(io::Error::other("read twice")));
    assert_eq!(again.unwrap().len(), 3);
    assert_eq!(
        cache.stats(),
        CacheStats {
            size: 100,
            used: 3,
            hits: 1,
            misses: 1,
            evicted: 0,
        }
    );
}

#[test]
fn the_part_read_longest_ago_goes_first() {
    let dir = TempDir::new().unwrap();
    let cache = Cache::open(dir.path(), 8).unwrap();
    read(&cache, "aaaa");
    read(&cache, "bbbb");
    read(&cache, "aaaa");
    assert_eq!(files(&dir), 2);
    read(&cache, "cccc");
    let stats = cache.stats();
    assert_eq!((stats.used, stats.evicted, files(&dir)), (8, 4, 2));
    for (key, here) in [("aaaa", true), ("cccc", true), ("bbbb", false)] {
        let part = cache.part(key, || Err(io::Error::other("gone")));
        assert_eq!(part.is_ok(), here, "{key}");
    }
}

#[test]
fn a_part_larger_than_the_cache_is_read_and_goes_with_the_next() {
    let dir = TempDir::new().unwrap();
    let cache = Cache::open(dir.path(), 2).unwrap();
    let large = cache.part("large", || Ok(b"large".to_vec())).unwrap();
    read(&cache, "next");
    assert_eq!((cache.stats().used, files(&dir)), (4, 1));
    // Whoever reads a part goes on reading it.
    assert_eq!(&*large.read_bytes(1..3).unwrap(), b"ar");
}

#[test]
fn the_parts_of_the_last_run_are_used_again() {
    let dir = TempDir::new().unwrap();
    let cache = Cache::open(dir.path(), 100).unwrap();
    read(&cache, "one");
    drop(cache);
    fs::write(dir.path().join("half.new"), "ha").unwrap();
    let cache = Cache::open(dir.path(), 100).unwrap();
    assert_eq!((cache.stats().used, files(&dir)), (3, 1));
    let part = cache.part("one", || Err(io::Error::other("read twice")));
    assert_eq!(&*part.unwrap().read_bytes(0..3).unwrap(), b"one");
}

#[test]
fn a_smaller_cache_makes_room_as_it_opens() {
    let dir = TempDir::new().unwrap();
    let cache = Cache::open(dir.path(), 100).unwrap();
    read(&cache, "aaaa");
    read(&cache, "bbbb");
    drop(cache);
    let cache = Cache::open(dir.path(), 4).unwrap();
    assert_eq!((cache.stats().used, files(&dir)), (4, 1));
}

#[test]
fn requests_for_one_part_at_once_share_one_read() {
    let dir = TempDir::new().unwrap();
    let cache = Cache::open(dir.path(), 100).unwrap();
    let (reads, start) = (AtomicUsize::new(0), Barrier::new(4));
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                start.wait();
                let load = || {
                    reads.fetch_add(1, Ordering::Relaxed);
                    thread::sleep(std::time::Duration::from_millis(50));
                    Ok(vec![1])
                };
                assert_eq!(cache.part("one", load).unwrap().len(), 1);
            });
        }
    });
    assert_eq!(reads.into_inner(), 1);
}

#[test]
fn a_failed_read_is_tried_again() {
    let dir = TempDir::new().unwrap();
    let cache = Cache::open(dir.path(), 100).unwrap();
    let failed = cache.part("one", || Err(io::Error::other("no answer")));
    assert_eq!(failed.unwrap_err().to_string(), "no answer");
    assert_eq!(read(&cache, "one"), b"one");
}

#[test]
fn a_part_the_disk_lost_is_read_again() {
    let dir = TempDir::new().unwrap();
    let cache = Cache::open(dir.path(), 100).unwrap();
    drop(cache.part("one", || Ok(b"one".to_vec())));
    for entry in fs::read_dir(dir.path()).unwrap() {
        fs::remove_file(entry.unwrap().path()).unwrap();
    }
    assert_eq!(read(&cache, "one"), b"one");
    assert_eq!(cache.stats().used, 3);
}

/// Under an encrypted `data_dir` (ADR 0160) the disk holds nothing of a snapshot that can be read.
#[test]
fn the_parts_are_encrypted_with_the_data_directory() {
    let dir = crate::vault::tests::unlocked();
    let place = dir.path().join("cache");
    for _ in 0..2 {
        let cache = Cache::open(&place, 1000).unwrap();
        assert_eq!(read(&cache, "secret"), b"secret");
        let part = fs::read_dir(&place).unwrap().next().unwrap().unwrap();
        let bytes = fs::read(part.path()).unwrap();
        assert!(bytes.starts_with(b"EDGEWIT\x01"));
        assert_eq!(cache.stats().used, bytes.len() as u64);
    }
}

#[test]
fn a_pruned_part_is_read_again() {
    let dir = TempDir::new().unwrap();
    let cache = Cache::open(dir.path(), 100).unwrap();
    let held = cache.part("one", || Ok(b"one".to_vec())).unwrap();
    read(&cache, "three");
    assert_eq!(cache.prune().unwrap(), 8);
    assert_eq!((cache.stats().used, files(&dir)), (0, 0));
    assert_eq!(held.read_bytes(0..3).unwrap().as_slice(), b"one");
    assert_eq!(read(&cache, "one"), b"one");
    assert_eq!((cache.stats().used, files(&dir)), (3, 1));
    assert_eq!(cache.prune().unwrap(), 3);
}
