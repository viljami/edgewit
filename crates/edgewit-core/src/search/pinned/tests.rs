use std::path::Path;

use super::{Pins, get, with};

#[test]
fn nothing_is_pinned_outside_with() {
    assert!(get(Path::new("/data/indices/a/0")).is_none());
    let empty = Pins::new();
    with(&empty, || {
        assert!(get(Path::new("/data/indices/a/0")).is_none());
    });
}
