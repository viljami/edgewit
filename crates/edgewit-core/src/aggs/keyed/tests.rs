use super::*;

fn bucket(count: u64) -> Bucket {
    Bucket {
        count,
        subs: Vec::new(),
    }
}

fn counts(keyed: Keyed) -> Vec<(Key, u64)> {
    keyed
        .into_sorted()
        .into_iter()
        .map(|(key, bucket)| (key, bucket.count))
        .collect()
}

#[test]
fn buckets_come_out_in_key_order_whatever_order_they_were_made_in() {
    let mut keyed = Keyed::default();
    for key in [5, 1, 3, 1] {
        keyed.bucket(Key::Long(key), || bucket(0)).count += 1;
    }
    assert_eq!(
        counts(keyed),
        vec![(Key::Long(1), 2), (Key::Long(3), 1), (Key::Long(5), 1)]
    );
}

#[test]
fn a_slot_asks_for_its_key_once_per_segment() {
    let mut keyed = Keyed::default();
    let mut asked = 0;
    for (segment, slot) in [(0, 2), (0, 2), (0, 0), (1, 2), (1, 2)] {
        keyed
            .slot(
                segment,
                4,
                slot,
                || {
                    asked += 1;
                    // Slot 2 is key 7 in both segments; slot 0 is key 1.
                    Key::Long(if slot == 2 { 7 } else { 1 })
                },
                || bucket(0),
            )
            .count += 1;
    }
    assert_eq!(asked, 3);
    assert_eq!(counts(keyed), vec![(Key::Long(1), 1), (Key::Long(7), 4)]);
}

#[test]
fn slots_and_keys_find_the_same_buckets() {
    let mut keyed = Keyed::default();
    keyed.bucket(Key::Text("b".into()), || bucket(0)).count += 1;
    keyed
        .slot(0, 1, 0, || Key::Text("b".into()), || bucket(0))
        .count += 1;
    assert_eq!(counts(keyed), vec![(Key::Text("b".into()), 2)]);
}

/// Slot `n` is key `n`, in every segment.
fn fill(keyed: &mut Keyed, segment: u32, slots: usize, seen: impl Iterator<Item = usize>) -> usize {
    let mut asked = 0;
    for slot in seen {
        let key = || {
            asked += 1;
            Key::Long(i64::try_from(slot).unwrap())
        };
        keyed.slot(segment, slots, slot, key, || bucket(0)).count += 1;
    }
    asked
}

#[test]
fn a_few_of_many_slots_keep_a_small_cache() {
    let mut keyed = Keyed::default();
    let asked = fill(&mut keyed, 0, 60_000, [7, 59_999, 7, 7, 59_999].into_iter());
    assert_eq!(asked, 2, "a slot seen again needs no key");
    assert!(keyed.cache.is_empty(), "no list of 60 000 slots for two");
    assert_eq!(keyed.seen.len(), 2);
    assert_eq!(
        counts(keyed),
        vec![(Key::Long(7), 3), (Key::Long(59_999), 2)]
    );
}

#[test]
fn the_cache_becomes_a_list_once_a_quarter_of_the_slots_was_seen() {
    let mut keyed = Keyed::default();
    assert_eq!(fill(&mut keyed, 0, 400, 0..99), 99);
    assert!(keyed.cache.is_empty());
    assert_eq!(fill(&mut keyed, 0, 400, 99..100), 1);
    assert_eq!(keyed.cache.len(), 400);
    assert!(keyed.seen.is_empty());
    // The slots seen before are still found without their keys, and new ones are added.
    assert_eq!(fill(&mut keyed, 0, 400, 0..200), 100);
    let counted = counts(keyed);
    assert_eq!(counted.len(), 200);
    assert_eq!(counted[0], (Key::Long(0), 2));
    assert_eq!(counted[199], (Key::Long(199), 1));
}

#[test]
fn another_segment_starts_a_new_cache() {
    let mut keyed = Keyed::default();
    fill(&mut keyed, 0, 60_000, [7].into_iter());
    assert_eq!(fill(&mut keyed, 1, 60_000, [7, 8].into_iter()), 2);
    assert_eq!(keyed.seen.len(), 2);
    assert_eq!(counts(keyed), vec![(Key::Long(7), 2), (Key::Long(8), 1)]);
}
