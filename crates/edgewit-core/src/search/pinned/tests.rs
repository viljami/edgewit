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

#[test]
fn a_search_holds_one_searcher_while_its_shard_refreshes() {
    use std::sync::Arc;

    use crate::{
        catalog::IndexMeta,
        mapping::Mappings,
        shard::{Change, Shard},
    };

    let dir = tempfile::tempdir().unwrap();
    let shard = Arc::new(Shard::open(dir.path(), 15 << 20, &Mappings::default()).unwrap());
    let index = |id: &str| {
        shard
            .write(id, |_| Ok(Change::Index("{}".to_owned())))
            .unwrap();
        shard.refresh().unwrap();
    };
    index("before");
    let targets = [(IndexMeta::new("logs").unwrap(), Arc::clone(&shard))];

    let (found, read_later) = super::holding(&targets, || {
        let found = shard.searcher().num_docs();
        index("during");
        (found, shard.searcher().num_docs())
    });

    assert_eq!(
        (found, read_later),
        (1, 1),
        "the hits are read where they were found"
    );
    assert_eq!(
        shard.searcher().num_docs(),
        2,
        "the next search sees the refresh"
    );
}

#[test]
fn a_pinned_shard_keeps_its_searcher_inside_a_search() {
    use std::sync::Arc;

    use crate::{
        catalog::IndexMeta,
        mapping::Mappings,
        shard::{Change, Shard},
    };

    let dir = tempfile::tempdir().unwrap();
    let shard = Arc::new(Shard::open(dir.path(), 15 << 20, &Mappings::default()).unwrap());
    let (path, opened) = shard.pin();
    shard
        .write("later", |_| Ok(Change::Index("{}".to_owned())))
        .unwrap();
    shard.refresh().unwrap();
    let targets = [(IndexMeta::new("logs").unwrap(), Arc::clone(&shard))];

    let seen = with(&Pins::from([(path, opened)]), || {
        super::holding(&targets, || shard.searcher().num_docs())
    });

    assert_eq!(
        seen, 0,
        "a scroll or point in time reads the shard as it was opened"
    );
}
