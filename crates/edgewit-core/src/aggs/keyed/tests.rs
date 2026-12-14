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
