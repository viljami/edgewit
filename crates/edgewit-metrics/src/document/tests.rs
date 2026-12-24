use rstest::rstest;

use super::{Bucket, NO_BOUND, explicit_buckets, exponential_buckets, instant};

#[rstest]
#[case::start(0, "1970-01-01T00:00:00.000000000Z")]
#[case::nanosecond(1_766_500_000_000_000_001, "2025-12-23T14:26:40.000000001Z")]
#[case::last(i64::MAX.cast_unsigned(), "2262-04-11T23:47:16.854775807Z")]
fn a_time_keeps_its_nanoseconds(#[case] nanos: u64, #[case] shown: &str) {
    assert_eq!(instant(nanos).as_deref(), Some(shown));
}

#[test]
fn a_time_after_2262_is_none() {
    assert_eq!(instant(i64::MAX.cast_unsigned() + 1), None);
}

fn bucket(min: f64, max: f64, count: u64) -> Bucket {
    Bucket { min, max, count }
}

#[test]
fn buckets_lie_between_the_bounds() {
    assert_eq!(
        explicit_buckets(&[1, 2, 0, 3], &[0.5, 1.0, 2.0]),
        [
            bucket(-NO_BOUND, 0.5, 1),
            bucket(0.5, 1.0, 2),
            bucket(2.0, NO_BOUND, 3)
        ]
    );
    assert_eq!(
        explicit_buckets(&[7], &[]),
        [bucket(-NO_BOUND, NO_BOUND, 7)]
    );
    assert_eq!(explicit_buckets(&[], &[]), []);
}

#[rstest]
#[case::base_2(0, 1, vec![bucket(2.0, 4.0, 5)])]
#[case::base_16(-2, -1, vec![bucket(0.0625, 1.0, 5)])]
#[case::base_root_of_2(1, 2, vec![bucket(2.0, 2.0 * std::f64::consts::SQRT_2, 5)])]
#[case::past_the_largest_number(0, i32::MAX, vec![bucket(f64::MAX, f64::MAX, 5)])]
fn exponential_buckets_grow_by_their_base(
    #[case] scale: i32,
    #[case] offset: i32,
    #[case] expected: Vec<Bucket>,
) {
    let found = exponential_buckets(scale, offset, &[5]);
    assert_eq!(found.len(), expected.len());
    for (found, expected) in found.iter().zip(&expected) {
        let near = |a: f64, b: f64| (a - b).abs() <= 1e-12 * b.abs();
        assert!(near(found.min, expected.min), "{found:?}");
        assert!(near(found.max, expected.max), "{found:?}");
        assert_eq!(found.count, expected.count);
    }
}
