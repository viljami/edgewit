use rstest::rstest;

use super::{Held, IndexStats};
use crate::{catalog::Catalog, catalog::IndexMeta, engine::Engine};

#[rstest]
#[case::none(&[], (0, 0))]
#[case::the_only_one(&[5], (0, 5))]
#[case::the_largest(&[1, 7, 2], (1, 7))]
#[case::the_first_of_two(&[1, 7, 7], (1, 7))]
fn the_largest_shard(#[case] sizes: &[u64], #[case] expected: (usize, u64)) {
    let held = |bytes: &u64| Held {
        docs: 0,
        bytes: *bytes,
    };
    let stats = IndexStats {
        created: 0,
        shards: sizes.iter().map(held).collect(),
    };
    assert_eq!(stats.largest_shard(), expected);
}

/// The first shard's directory holds those of the others, which it does not count.
#[test]
fn shards_are_measured_one_by_one() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = std::sync::Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("many").unwrap();
    meta.settings.number_of_shards = 3;
    engine.catalog().create(meta.clone()).unwrap();
    engine.stats_of("many").unwrap();
    let shard = |number| engine.shard_dir(&meta, number);
    std::fs::write(shard(2).join("extra"), vec![0; 100_000]).unwrap();

    let stats = engine.stats_of("many").unwrap();

    assert_eq!(stats.shards.len(), 3);
    assert_eq!(stats.shards[0], stats.shards[1]);
    assert_eq!(stats.shards[2].bytes, stats.shards[1].bytes + 100_000);
    assert_eq!(stats.bytes(), super::dir_size(&shard(0)));
    assert_eq!((stats.created, stats.docs()), (meta.creation_date, 0));
}
