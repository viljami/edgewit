//! Which answers stay when there is no room for all.

use super::*;

fn entry(bytes: u64, tally: &Arc<Tally>, mappings: &Arc<Mappings>) -> Entry {
    let kept = Kept {
        hits: Vec::new(),
        total: bytes,
        max_score: None,
        stopped: false,
        states: None,
    };
    Entry {
        segments: Segments::new(),
        mappings: Arc::clone(mappings),
        kept: Arc::new(kept),
        bytes,
        asked: 0,
        tally: Arc::clone(tally),
    }
}

fn key(shard: u64, text: &str) -> Key {
    (shard, Arc::from(text))
}

#[test]
fn the_answer_not_asked_for_the_longest_goes_first() {
    let (tally, mappings) = (Arc::default(), Arc::default());
    let place = Place {
        text: String::new(),
        segments: Segments::new(),
        mappings: Arc::clone(&mappings),
    };
    let mut all = All::default();
    let put = |all: &mut All, name: &str, bytes| {
        all.put(key(1, name), entry(bytes, &tally, &mappings), 100);
    };
    let is_there = |all: &mut All, name: &str| all.get(&key(1, name), &place).is_some();
    put(&mut all, "a", 40);
    put(&mut all, "b", 40);
    assert!(is_there(&mut all, "a"));
    put(&mut all, "c", 40);
    assert_eq!((all.bytes, all.entries.len(), all.order.len()), (80, 2, 2));
    assert_eq!(tally.evictions.load(Ordering::Relaxed), 1);
    assert!(!is_there(&mut all, "b"));
    // The same request takes the place of what it had.
    put(&mut all, "a", 60);
    assert_eq!((all.bytes, all.entries.len(), all.order.len()), (100, 2, 2));
    assert_eq!(tally.bytes.load(Ordering::Relaxed), 100);
    assert_eq!(tally.evictions.load(Ordering::Relaxed), 1);
    put(&mut all, "d", 100);
    assert_eq!((all.bytes, all.entries.len()), (100, 1));
    assert_eq!(tally.evictions.load(Ordering::Relaxed), 3);
}

#[test]
fn an_answer_is_for_the_same_segments_and_mappings() {
    let (tally, mappings) = (Arc::default(), Arc::<Mappings>::default());
    let mut all = All::default();
    all.put(key(1, "a"), entry(1, &tally, &mappings), 100);
    let segment = SegmentId::generate_random();
    let mut found = |segments: Segments, mappings: &Arc<Mappings>, shard| {
        let place = Place {
            text: String::new(),
            segments,
            mappings: Arc::clone(mappings),
        };
        all.get(&key(shard, "a"), &place).is_some()
    };
    assert!(found(Segments::new(), &mappings, 1));
    assert!(!found(Segments::from([(segment, None)]), &mappings, 1));
    assert!(!found(Segments::new(), &Arc::default(), 1));
    assert!(!found(Segments::new(), &mappings, 2));
}

#[test]
fn one_shard_is_forgotten_alone() {
    let (tally, mappings) = (Arc::default(), Arc::default());
    let mut all = All::default();
    for (shard, name) in [(1, "a"), (1, "b"), (2, "a")] {
        all.put(key(shard, name), entry(10, &tally, &mappings), 100);
    }
    all.forget(|shard| shard == 1);
    assert_eq!((all.bytes, all.entries.len(), all.order.len()), (10, 1, 1));
    assert_eq!(tally.bytes.load(Ordering::Relaxed), 10);
    assert_eq!(tally.evictions.load(Ordering::Relaxed), 0);
}

#[test]
fn a_shard_counts_what_it_keeps_until_it_is_gone() {
    let shelf = Shelf::default();
    let mappings = Arc::<Mappings>::default();
    let place = |text: &str| Place {
        text: text.to_owned(),
        segments: Segments::new(),
        mappings: Arc::clone(&mappings),
    };
    let kept = || Kept {
        hits: Vec::new(),
        total: 7,
        max_score: None,
        stopped: false,
        states: None,
    };
    assert!(shelf.get(&place("a")).is_none());
    shelf.keep(place("a"), kept());
    assert_eq!(shelf.get(&place("a")).map(|kept| kept.total), Some(7));
    let counts = shelf.counts();
    assert_eq!((counts.hits, counts.misses, counts.evictions), (1, 1, 0));
    assert!(counts.bytes > size_of::<Entry>() as u64);
    shelf.clear();
    assert!(shelf.get(&place("a")).is_none());
    assert_eq!(shelf.counts(), Counts { bytes: 0, ..counts });

    shelf.keep(place("a"), kept());
    let shard = shelf.shard;
    drop(shelf);
    assert!(!all().entries.keys().any(|(of, _)| *of == shard));
}

#[test]
fn hits_and_aggregations_take_their_bytes() {
    let mut kept = Kept {
        hits: Vec::new(),
        total: 0,
        max_score: None,
        stopped: false,
        states: None,
    };
    let empty = kept.bytes(100);
    assert_eq!(empty, size_of::<Entry>() as u64 + 100);
    kept.states = Some(States {
        plans: Vec::new(),
        states: vec![0; 50],
    });
    assert_eq!(kept.bytes(100), empty + 150);
}
