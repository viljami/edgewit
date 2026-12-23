use tempfile::TempDir;

use super::*;

#[test]
fn the_cache_opens_once_with_its_limit() {
    let dir = TempDir::new().unwrap();
    let place = Place::new(dir.path());
    place.limit(7);
    assert_eq!(place.stats().size, 7);
    assert!(!dir.path().join(DIR).exists());
    let cache = place.get().unwrap();
    assert!(Arc::ptr_eq(&cache, &place.get().unwrap()));
    cache.part("one", || Ok(vec![1])).unwrap();
    let stats = place.stats();
    assert_eq!((stats.size, stats.used), (7, 1));
}

#[test]
fn what_an_ended_node_was_making_is_removed() {
    let dir = TempDir::new().unwrap();
    let place = Place::new(dir.path());
    place.clean().unwrap();
    fs::create_dir_all(place.builds().join("0")).unwrap();
    place.clean().unwrap();
    assert!(!place.builds().exists());
}
