use rstest::rstest;

use super::*;
use crate::definition::Purpose;

const fn zoom(minutes: i64, grows: bool) -> Zoom {
    Zoom {
        minutes,
        grows,
        looks: 3,
        times: (MINUTE, 1001 * MINUTE),
    }
}

/// An answer with a bucket of `every` minutes for each of these minutes, in which its first document is.
fn answer(every: i64, minutes: &[i64]) -> Value {
    let bucket = |at: &i64| json!({"key": at.div_euclid(every) * every * MINUTE, "doc_count": 1, "first": {"value": at * MINUTE}});
    let buckets: Vec<Value> = minutes.iter().map(bucket).collect();
    json!({"aggregations": {"buckets": {"buckets": buckets}}})
}

#[rstest]
#[case::more_buckets_than_are_looked_at(2, Some(2000 - 2 * 256))]
#[case::as_many(4, None)]
fn only_the_newest_256_buckets_count(#[case] minutes: i64, #[case] since: Option<i64>) {
    let body = json!({
        "name": "f", "time_field": "ts", "indices": ["i"],
        "forecast_interval": {"period": {"interval": 1, "unit": "Minutes"}}
    });
    let forecaster = Definition::of(Purpose::Forecast, &body).expect("a forecaster");
    let zoom = Zoom {
        // 256 buckets of 4 minutes are exactly all of them.
        times: (976 * MINUTE, 2000 * MINUTE),
        ..zoom(minutes, false)
    };
    let search = zoom.body(&forecaster, Of::All);
    let range = search["query"]["bool"]["filter"][0]["range"]["ts"]["gte"].as_i64();
    assert_eq!(range, since.map(|since| since * MINUTE));
}

#[rstest]
#[case::about_a_bucket(10, &[0, 11, 22], Seen::Gap(Some(11)))]
#[case::of_two_in_the_middle(10, &[0, 11, 25], Seen::Gap(Some(13)))]
#[case::more_than_half_a_bucket(10, &[9, 15], Seen::Gap(Some(6)))]
#[case::two_at_once(10, &[0, 0, 11], Seen::Gap(Some(11)))]
#[case::in_a_row(10, &[19, 20], Seen::Next(Zoom { minutes: 5, looks: 4, ..zoom(10, false) }))]
#[case::half_a_bucket(10, &[9, 14, 29], Seen::Gap(Some(10)))]
#[case::not_even_half_a_bucket(10, &[9, 14], Seen::Next(Zoom { minutes: 5, looks: 4, ..zoom(10, false) }))]
#[case::two_buckets(10, &[0, 20, 40], Seen::Next(Zoom { minutes: 20, looks: 4, ..zoom(10, true) }))]
#[case::nothing(10, &[], Seen::Next(Zoom { minutes: 5, looks: 4, ..zoom(10, false) }))]
#[case::nothing_in_a_minute(1, &[], Seen::Next(Zoom { minutes: 2, looks: 4, ..zoom(1, true) }))]
fn a_look_finds_the_gap_or_says_what_is_next(
    #[case] minutes: i64,
    #[case] times: &[i64],
    #[case] expected: Seen,
) {
    assert_eq!(zoom(minutes, false).read(&answer(minutes, times)), expected);
}

#[test]
fn once_buckets_got_longer_they_do_not_get_shorter() {
    let Seen::Next(next) = zoom(10, true).read(&json!({})) else {
        panic!("there is nothing to find");
    };
    assert_eq!((next.minutes, next.grows), (20, true));
}

#[rstest]
#[case::none(&[], None)]
#[case::one(&[4], Some(4))]
#[case::two(&[4, 7], Some(6))]
#[case::two_equal(&[4, 4], Some(4))]
#[case::three(&[1, 2, 9], Some(2))]
#[case::four(&[1, 2, 8, 9], Some(5))]
fn the_middle_of_two_is_their_mean(#[case] sorted: &[i64], #[case] expected: Option<i64>) {
    assert_eq!(middle(sorted), expected);
}
