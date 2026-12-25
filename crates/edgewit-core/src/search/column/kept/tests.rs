//! What is kept stays under its limit.

use std::collections::BTreeMap;

use tantivy::index::SegmentId;

use super::All;

#[test]
fn what_is_kept_has_a_limit() {
    let segment = SegmentId::generate_random();
    let mut all = All {
        found: BTreeMap::new(),
        bytes: 0,
    };
    let mut kept = |path: &str, bytes| {
        all.keep((segment, path.to_owned()), (), bytes, 10);
        let paths: Vec<&str> = all.found.keys().map(|(_, path)| path.as_str()).collect();
        (paths.concat(), all.bytes)
    };
    assert_eq!(kept("a", 4), ("a".to_owned(), 4));
    assert_eq!(kept("a", 4), ("a".to_owned(), 4));
    assert_eq!(kept("b", 6), ("ab".to_owned(), 10));
    assert_eq!(kept("c", 11), ("ab".to_owned(), 10));
    assert_eq!(kept("d", 1), ("d".to_owned(), 1));
    assert_eq!(kept("e", 10), ("e".to_owned(), 10));
}
