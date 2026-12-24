//! `auto_date_histogram` and `variable_width_histogram` over an index.

use super::{buckets::index_of, json, rstest};
use serde_json::Value;

const HOUR: i64 = 3_600_000;
const DAY: i64 = 24 * HOUR;

/// The buckets that `times` fall in when `count` are wanted, each as its key and its count, and how long each is.
fn of_times(times: &[Value], body: &Value) -> (Vec<(i64, u64)>, String) {
    let index = index_of(times.iter().map(|when| json!({"when": when})));
    let mut body = body.clone();
    body["field"] = "when".into();
    let shown = index
        .aggregate("visits", &json!({"x": {"auto_date_histogram": body}}))
        .unwrap();
    let buckets = shown["x"]["buckets"].as_array().unwrap();
    let row = |bucket: &Value| {
        let number = |name: &str| &bucket[name];
        (
            number("key").as_i64().unwrap(),
            number("doc_count").as_u64().unwrap(),
        )
    };
    let interval = shown["x"]["interval"].as_str().unwrap().to_owned();
    (buckets.iter().map(row).collect(), interval)
}

/// The unit is the shortest whose longest buckets are few enough, and the buckets as short as fit.
#[rstest]
#[case::seconds(&[10_000, 12_000], 3, "1s", &[(10_000, 1), (11_000, 0), (12_000, 1)])]
#[case::as_many_as_wanted(&[10_000, 13_000], 4, "1s", &[(10_000, 1), (11_000, 0), (12_000, 0), (13_000, 1)])]
#[case::one_more(&[10_000, 15_000], 5, "5s", &[(10_000, 1), (15_000, 1)])]
#[case::half_a_minute(&[0, 59_000], 2, "30s", &[(0, 1), (30_000, 1)])]
#[case::a_minute(&[0, 61_000], 2, "1m", &[(0, 1), (60_000, 1)])]
#[case::half_a_day(&[0, 23 * HOUR], 2, "12h", &[(0, 1), (12 * HOUR, 1)])]
#[case::a_week(&[0, 13 * DAY], 2, "7d", &[(0, 1), (7 * DAY, 1)])]
#[case::a_month(&[0, 14 * DAY], 2, "1M", &[(0, 2)])]
#[case::a_quarter(&[0, 31 * DAY, 150 * DAY], 2, "3M", &[(0, 2), (90 * DAY, 1)])]
#[case::five_years(&[0, 365 * DAY, 9 * 365 * DAY], 2, "5y", &[(0, 2), (1826 * DAY, 1)])]
#[case::a_century(&[0, 100 * 365 * DAY], 1, "100y", &[(0, 2)])]
#[case::before_1970(&[-1, 0], 1, "5s", &[(-1000, 2)])]
fn buckets_are_as_long_as_it_takes(
    #[case] times: &[i64],
    #[case] count: usize,
    #[case] length: &str,
    #[case] expected: &[(i64, u64)],
) {
    let times: Vec<Value> = times.iter().map(|time| json!(time)).collect();

    let (buckets, interval) = of_times(&times, &json!({"buckets": count}));

    assert_eq!((buckets.as_slice(), interval.as_str()), (expected, length));
}

/// Which of its values a segment comes to first makes no difference.
#[rstest]
#[case::the_last_first(vec![9 * DAY, 3 * HOUR, 0])]
#[case::the_first_first(vec![0, 3 * HOUR, 9 * DAY])]
fn the_order_of_the_times_does_not_matter(#[case] times: Vec<i64>) {
    let times: Vec<Value> = times.iter().map(|time| json!(time)).collect();

    let (buckets, interval) = of_times(&times, &json!({"buckets": 2}));

    assert_eq!(
        (buckets, interval),
        (vec![(0, 2), (7 * DAY, 1)], "7d".into())
    );
}

/// As in OpenSearch, a document counts once for each unit that its times were in when the shard came to it.
#[test]
fn a_document_with_two_times_may_count_twice() {
    let apart = [json!([0, 40 * DAY])];
    let together = [json!([0, 10])];

    assert_eq!(of_times(&apart, &json!({"buckets": 1})).0, [(0, 2)]);
    assert_eq!(of_times(&together, &json!({"buckets": 1})).0, [(0, 1)]);
}

#[test]
fn a_document_that_counts_twice_adds_twice_to_the_metrics_inside() {
    let index = index_of([
        json!({"when": [0, 40 * DAY], "n": 5}),
        json!({"when": 1, "n": 2}),
    ]);
    let aggs = json!({"x": {
        "auto_date_histogram": {"field": "when", "buckets": 1},
        "aggs": {"sum": {"sum": {"field": "n"}}},
    }});

    let shown = index.aggregate("visits", &aggs).unwrap();

    let bucket = &shown["x"]["buckets"][0];
    assert_eq!(
        (&bucket["doc_count"], &bucket["sum"]["value"]),
        (&json!(3), &json!(12.0))
    );
}

/// OpenSearch fails with a `no_such_element_exception` when a year is the least.
#[test]
fn a_year_may_be_the_least() {
    let body = json!({"buckets": 3, "minimum_interval": "year"});

    let (buckets, interval) = of_times(&[json!(0), json!(DAY)], &body);

    assert_eq!((buckets, interval), (vec![(0, 2)], "1y".into()));
}

/// Times so far apart that even the years between them are too many are refused before they fill the memory.
#[test]
fn half_a_million_years_are_too_many_buckets() {
    let index = index_of([
        json!({"when": 0}),
        json!({"when": 8_000_000_000_000_000_i64}),
    ]);
    let aggs = json!({"x": {"auto_date_histogram": {"field": "when", "buckets": 3}}});

    let refused = index.aggregate("visits", &aggs).unwrap_err();

    let why = refused.detail.unwrap().caused_by.unwrap().reason;
    assert!(
        why.starts_with("Trying to create too many buckets"),
        "{why}"
    );
}

/// The numbers of a bucket and the documents that the metrics inside see are the same, whatever the order the numbers
/// came in. OpenSearch mixes the documents up unless they came sorted.
#[test]
fn the_metrics_of_a_bucket_are_those_of_its_numbers() {
    let numbers = [90, 1, 50, 2, 91, 52, 3, 51];
    let index = index_of(numbers.map(|x| json!({"x": x})));
    let aggs = |options: Value| {
        let mut body = json!({"field": "x", "buckets": 3});
        body.as_object_mut()
            .unwrap()
            .extend(options.as_object().unwrap().clone());
        json!({"x": {
            "variable_width_histogram": body,
            "aggs": {"least": {"min": {"field": "x"}}, "most": {"max": {"field": "x"}}},
        }})
    };

    for options in [json!({}), json!({"shard_size": 4, "initial_buffer": 3})] {
        let shown = index.aggregate("visits", &aggs(options)).unwrap();

        let buckets = shown["x"]["buckets"].as_array().unwrap();
        let rows: Vec<Value> = buckets
            .iter()
            .map(|bucket| {
                assert_eq!(bucket["least"]["value"], bucket["min"], "{shown}");
                assert_eq!(bucket["most"]["value"], bucket["max"], "{shown}");
                json!([
                    bucket["min"],
                    bucket["key"],
                    bucket["max"],
                    bucket["doc_count"]
                ])
            })
            .collect();
        let expected = json!([
            [1.0, 2.0, 3.0, 3],
            [50.0, 51.0, 52.0, 3],
            [90.0, 90.5, 91.0, 2]
        ]);
        assert_eq!(json!(rows), expected);
    }
}
