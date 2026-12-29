//! A context that is open, and one that has ended, in the counters of its shards.

use edgewit_core::{catalog::IndexMeta, mapping::Mappings};
use rstest::rstest;

use super::*;

#[rstest]
#[case::scroll(true)]
#[case::point_in_time(false)]
fn a_context_counts_at_its_shards_until_it_ends(#[case] scroll: bool) {
    let dir = tempfile::tempdir().unwrap();
    let shard = Arc::new(Shard::open(dir.path(), 15 << 20, &Mappings::default()).unwrap());
    let targets = [(IndexMeta::new("logs").unwrap(), Arc::clone(&shard))];
    let counts = || {
        let now = shard.counters.snapshot();
        let (of, other) = if scroll {
            (now.scrolls, now.pits)
        } else {
            (now.pits, now.scrolls)
        };
        assert_eq!((other.current, other.total), (0, 0));
        (of.current, of.total)
    };

    let one = Counted::over(&targets, scroll);
    let two = Counted::over(&targets, scroll);
    assert_eq!(counts(), (2, 0));
    drop(one);
    assert_eq!(counts(), (1, 1));
    drop(two);
    assert_eq!(counts(), (0, 2));
}
