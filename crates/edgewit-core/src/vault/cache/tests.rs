use super::*;

fn part(first: u64) -> Part {
    ([1; 32], first, 0)
}

fn bytes(len: usize) -> OwnedBytes {
    OwnedBytes::new(vec![b'x'; len])
}

fn kept(cache: &Cache) -> Vec<u64> {
    (0..10)
        .filter(|at| cache.get(&part(*at)).is_some())
        .collect()
}

#[test]
fn a_part_is_found_by_its_file_and_place() {
    let cache = Cache::new(100);
    cache.put(part(1), &OwnedBytes::new(b"content".to_vec()));
    assert_eq!(cache.get(&part(1)).unwrap().as_slice(), b"content");
    for other in [part(2), ([2; 32], 1, 0), ([1; 32], 1, 1)] {
        assert!(cache.get(&other).is_none());
    }
}

#[test]
fn the_parts_not_used_for_the_longest_time_make_room() {
    let cache = Cache::new(100);
    for at in 0..4 {
        cache.put(part(at), &bytes(25));
    }
    assert_eq!(kept(&cache), [0, 1, 2, 3]);
    cache.get(&part(0));

    cache.put(part(4), &bytes(20));
    cache.put(part(5), &bytes(5));

    assert_eq!(kept(&cache), [0, 2, 3, 4, 5]);
}

#[test]
fn parts_that_were_never_read_go_in_the_order_they_came() {
    let cache = Cache::new(100);
    for at in 0..9 {
        cache.put(part(at), &bytes(25));
    }
    assert_eq!(kept(&cache), [5, 6, 7, 8]);
}

#[test]
fn a_part_put_again_takes_its_room_once() {
    let cache = Cache::new(100);
    for _ in 0..10 {
        cache.put(part(0), &bytes(25));
    }
    for at in 1..4 {
        cache.put(part(at), &bytes(25));
    }
    assert_eq!(kept(&cache), [0, 1, 2, 3]);
}

#[test]
fn a_large_part_does_not_push_the_others_out() {
    let cache = Cache::new(100);
    cache.put(part(0), &bytes(25));
    cache.put(part(1), &bytes(26));
    assert_eq!(kept(&cache), [0]);
}
