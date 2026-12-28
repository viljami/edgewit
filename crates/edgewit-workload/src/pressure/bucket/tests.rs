use super::*;

#[test]
fn a_bucket_starts_full_and_fills_up_to_its_burst() {
    let mut bucket = Bucket::default();
    let mut take = |now| bucket.take(now, 0.5, 2.0);
    let first = [take(0.0), take(0.0), take(0.0)];
    assert_eq!(first, [true, true, false]);
    assert_eq!([take(1.0), take(2.0), take(2.0)], [false, true, false]);
    let much_later = [take(100.0), take(100.0), take(100.0)];
    assert_eq!(much_later, [true, true, false]);
}

#[test]
fn other_limits_fill_it_again() {
    let mut bucket = Bucket::default();
    assert!(bucket.take(0.0, 0.5, 1.0));
    assert!(!bucket.take(0.0, 0.5, 1.0));
    assert!(bucket.take(0.0, 0.5, 1.5));
    assert!(!bucket.take(0.0, 0.5, 1.5));
    assert!(bucket.take(0.0, 0.6, 1.5));
}
