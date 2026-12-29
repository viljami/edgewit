use super::Splittable;

/// What Java 25 gives for `new SplittableRandom(12345).split()`.
#[test]
fn numbers_are_those_of_java() {
    let mut random = Splittable::split_from(12_345);
    let numbers: Vec<(u32, u32)> = (0..4).map(|_| (random.below(7), random.below(8))).collect();
    assert_eq!(numbers, [(2, 5), (5, 1), (1, 6), (2, 2)]);
}

/// With this bound every second number is thrown away.
#[test]
fn no_number_is_more_likely() {
    let mut random = Splittable::split_from(12_345);
    let numbers: Vec<u32> = (0..6).map(|_| random.below((1 << 30) + 1)).collect();
    let expected = [
        19_823_043,
        175_359_012,
        478_303_059,
        372_105_077,
        815_663_932,
        1_038_868_044,
    ];
    assert_eq!(numbers, expected);
}

#[test]
fn a_shuffle_keeps_every_item() {
    let mut items: Vec<u32> = (0..100).collect();
    Splittable::split_from(1).shuffle(&mut items);
    assert_ne!(items, (0..100).collect::<Vec<_>>());
    items.sort_unstable();
    assert_eq!(items, (0..100).collect::<Vec<_>>());
}

#[test]
fn nothing_can_be_shuffled() {
    let mut none: [u32; 0] = [];
    Splittable::split_from(1).shuffle(&mut none);
    let mut one = [7];
    Splittable::split_from(1).shuffle(&mut one);
    assert_eq!(one, [7]);
}
