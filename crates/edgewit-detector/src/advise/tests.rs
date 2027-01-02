use std::collections::BTreeMap;

use rstest::rstest;

use super::{
    zoom::{Seen, Zoom, first},
    *,
};
use crate::definition::Purpose;

const HOUR: i64 = 60 * MINUTE;

fn forecaster(categories: &[&str]) -> Definition {
    let body = json!({
        "name": "f1", "time_field": "ts", "indices": ["sales"], "category_field": categories,
        "forecast_interval": {"period": {"interval": 1, "unit": "Minutes"}},
    });
    Definition::of(Purpose::Forecast, &body).expect("a forecaster")
}

/// What a search with the `body` answers about documents of these `times`.
fn answer(body: &Value, times: &[i64]) -> Value {
    let clauses = body["query"]["bool"]["filter"].as_array();
    let range = clauses
        .into_iter()
        .flatten()
        .find_map(|clause| clause.get("range"));
    let bound = |name: &str| range.and_then(|range| range["ts"][name].as_i64());
    let (from, to) = (bound("gte"), bound("lt"));
    let found = times.iter().copied();
    let found = found.filter(|time| from.is_none_or(|from| *time >= from));
    let found: Vec<i64> = found
        .filter(|time| to.is_none_or(|to| *time < to))
        .collect();
    let aggregations = &body["aggregations"];
    if aggregations.get("oldest").is_some() {
        return json!({
            "hits": {"total": {"value": found.len()}},
            "aggregations": {
                "oldest": {"value": found.iter().min()}, "newest": {"value": found.iter().max()}
            }
        });
    }
    let (name, aggregation) = aggregations
        .as_object()
        .and_then(|aggregations| aggregations.iter().next())
        .expect("an aggregation");
    let histogram = &aggregation["date_histogram"];
    let millis = |name: &str| {
        let text = histogram[name].as_str()?;
        let minutes = text.strip_suffix("ms").is_none();
        let number: i64 = text.trim_end_matches(['m', 's']).parse().ok()?;
        Some(if minutes { number * MINUTE } else { number })
    };
    let every = millis("fixed_interval").unwrap_or(MINUTE);
    let offset = millis("offset").unwrap_or(0);
    let mut buckets: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    for time in found {
        let key = time - (time - offset).rem_euclid(every);
        buckets.entry(key).or_default().push(time);
    }
    let buckets = buckets.into_iter().map(|(key, times)| {
        json!({"key": key, "doc_count": times.len(), "first": {"value": times.iter().min()}})
    });
    json!({"aggregations": {(name): {"buckets": buckets.collect::<Vec<_>>()}}})
}

/// The gap that is found between documents of these `times`, and after how many looks.
fn gap(times: &[i64]) -> (Option<i64>, usize) {
    let forecaster = forecaster(&[]);
    let of = Of::Filtered(None);
    let Some(mut zoom) = Zoom::begin(&answer(&first(&forecaster, of), times)) else {
        return (None, 0);
    };
    for looks in 1.. {
        match zoom.read(&answer(&zoom.body(&forecaster, of), times)) {
            Seen::Gap(gap) => return (gap, looks),
            Seen::Next(next) => zoom = next,
        }
    }
    (None, 0)
}

fn every(step: i64, count: i64) -> Vec<i64> {
    (0..count).map(|at| 1_700_000_000_000 + at * step).collect()
}

#[rstest]
#[case::each_minute(every(MINUTE, 400), (Some(1), 1))]
#[case::each_second(every(1000, 4000), (Some(1), 1))]
#[case::each_hour(every(HOUR, 900), (Some(60), 1))]
#[case::each_day(every(24 * HOUR, 1000), (Some(1440), 1))]
#[case::each_hour_with_two_together([every(HOUR, 90), every(HOUR, 90)].concat(), (Some(60), 2))]
#[case::one(every(HOUR, 1), (None, 0))]
#[case::at_the_same_time(vec![5; 9], (None, 0))]
#[case::two(every(HOUR, 2), (Some(60), 2))]
#[case::in_bursts((0..20).flat_map(|day| every(MINUTE, 30).into_iter().map(move |time| time + day * 24 * HOUR)).collect(), (Some(1440), 5))]
fn the_time_between_documents(#[case] times: Vec<i64>, #[case] expected: (Option<i64>, usize)) {
    assert_eq!(gap(&times), expected);
}

#[test]
fn after_eleven_looks_the_search_chooses_the_buckets() {
    let forecaster = forecaster(&[]);
    let of = Of::Filtered(None);
    let times = json!({
        "hits": {"total": {"value": 9}},
        "aggregations": {"oldest": {"value": 0.0}, "newest": {"value": 1e9}}
    });
    let mut zoom = Zoom::begin(&times).expect("a first look");
    for _ in 0..11 {
        assert!(
            zoom.body(&forecaster, of)["aggregations"]["buckets"]["date_histogram"].is_object()
        );
        zoom = match zoom.read(&json!({})) {
            Seen::Next(next) => next,
            Seen::Gap(gap) => panic!("found {gap:?}"),
        };
    }
    let search = zoom.body(&forecaster, of);
    assert_eq!(
        search["aggregations"]["buckets"]["auto_date_histogram"],
        json!({"field": "ts", "buckets": 256})
    );
    let bucket = |time: i64| json!({"doc_count": 1, "first": {"value": time}});
    let buckets = json!([bucket(0), bucket(10 * MINUTE), bucket(13 * MINUTE + 1)]);
    assert_eq!(
        zoom.read(&json!({"aggregations": {"buckets": {"buckets": buckets}}})),
        Seen::Gap(Some(4))
    );
    assert_eq!(zoom.read(&json!({})), Seen::Gap(None));
}

#[rstest]
#[case::more_than_it_takes(every(MINUTE, 40), 1, true)]
#[case::just_enough(every(MINUTE, 39), 1, true)]
#[case::too_few(every(MINUTE, 38), 1, false)]
#[case::with_a_hole([every(MINUTE, 20), every(MINUTE, 39)[21..].to_vec()].concat(), 1, false)]
#[case::too_rare(every(HOUR, 100), 1, false)]
#[case::each_in_its_own(every(HOUR, 100), 60, true)]
#[case::too_few_together(every(MINUTE, 100), 5, false)]
fn rows_to_learn_from(#[case] times: Vec<i64>, #[case] minutes: i64, #[case] expected: bool) {
    let forecaster = forecaster(&[]);
    let newest = times.iter().max().expect("a time") + 1;
    let search = counts(&forecaster, Of::All, minutes * MINUTE, newest);
    assert_eq!(
        enough(&forecaster, &answer(&search, &times), minutes * MINUTE),
        expected
    );
}

#[test]
fn a_histogram_counts_what_it_is_asked_for() {
    let forecaster = forecaster(&["r"]);
    let entity = Entity(vec![("r".into(), "a".into())]);
    let filter =
        |of| counts(&forecaster, of, 2 * MINUTE, 10_000_001)["query"]["bool"]["filter"].clone();
    let range =
        json!({"range": {"ts": {"gte": 5_200_001, "lt": 10_000_001, "format": "epoch_millis"}}});
    let all = json!({"match_all": {"boost": 1.0}});
    let term = json!({"term": {"r": {"value": "a"}}});
    assert_eq!(filter(Of::All), json!([range]));
    assert_eq!(filter(Of::Filtered(None)), json!([all, range]));
    assert_eq!(
        filter(Of::Filtered(Some(&entity))),
        json!([all, term, range])
    );
}

#[rstest]
#[case(1, Some(2))]
#[case(2, Some(5))]
#[case(7, Some(10))]
#[case(61, Some(120))]
#[case(43_199, Some(43_200))]
#[case(43_200, Some(65_536))]
#[case(65_536, None)]
fn lengths_are_tried_in_turn(#[case] minutes: i64, #[case] expected: Option<i64>) {
    assert_eq!(longer(minutes), expected);
}

#[test]
fn the_entity_in_the_middle_is_taken() {
    let one = forecaster(&["r"]);
    let bucket = |key: Value, count: u64| json!({"key": key, "doc_count": count});
    let found = |buckets: Value| json!({"aggregations": {"entities": {"buckets": buckets}}});
    let answer = found(json!([
        bucket(json!("c"), 9),
        bucket(json!("a"), 1),
        bucket(json!("b"), 5),
        bucket(json!("d"), 7)
    ]));
    assert_eq!(
        middle_of(&one, &answer),
        Some(Entity(vec![("r".into(), "b".into())]))
    );
    let many = (0..7).map(|at| bucket(json!(at.to_string()), at));
    assert_eq!(
        middle_of(&one, &found(many.collect())),
        Some(Entity(vec![("r".into(), "3".into())]))
    );
    assert_eq!(middle_of(&one, &found(json!([]))), None);
    assert_eq!(
        entities(&one, 1)["aggregations"]["entities"]["terms"]["field"],
        "r"
    );
    let two = forecaster(&["r", "s"]);
    let answer = found(json!([bucket(json!({"r": "a", "s": "x"}), 3)]));
    let expected = Entity(vec![("r".into(), "a".into()), ("s".into(), "x".into())]);
    assert_eq!(middle_of(&two, &answer), Some(expected));
    assert_eq!(
        entities(&two, 1)["aggregations"]["entities"]["composite"]["size"],
        1000
    );
}

#[test]
fn entities_are_looked_for_in_intervals_of_an_hour_at_least() {
    let search = entities(&forecaster(&["r"]), 200 * HOUR);
    assert_eq!(
        search["query"]["bool"]["filter"],
        json!([{"range": {"ts": {"gte": 160 * HOUR, "lte": 200 * HOUR, "format": "epoch_millis"}}}])
    );
}

#[rstest]
#[case::none_late(0, 0)]
#[case::from_the_future(-5, 0)]
#[case::a_little(1, 2)]
#[case::an_interval(MINUTE, 2)]
#[case::more_than_two(2 * MINUTE + 1, 4)]
fn the_wait_is_an_interval_longer_than_the_newest_is_ago(#[case] ago: i64, #[case] expected: i64) {
    let now = 100 * HOUR;
    assert_eq!(
        delay(&forecaster(&[]), now - ago, now),
        Period::minutes(expected)
    );
}

#[rstest]
#[case::few((0, 5 * MINUTE), 1, 40)]
#[case::as_many_as_there_are((0, 399 * MINUTE), 1, 399)]
#[case::of_longer_intervals((0, 399 * MINUTE), 5, 79)]
#[case::not_too_many((0, 20_000 * MINUTE), 1, 10_000)]
fn rows_of_the_past(#[case] times: (i64, i64), #[case] minutes: i64, #[case] expected: usize) {
    assert_eq!(history(&forecaster(&[]), times, minutes), expected);
}

#[test]
fn the_newest_of_all_documents_is_asked_for() {
    let search = newest(&forecaster(&[]));
    let times = json!({"oldest": {"min": {"field": "ts"}}, "newest": {"max": {"field": "ts"}}});
    assert_eq!(
        (&search["query"], &search["aggregations"]),
        (&json!({"bool": {"filter": []}}), &times)
    );
}

#[test]
fn the_history_is_what_lies_between_the_oldest_and_the_newest() {
    let times = (10 * MINUTE, 110 * MINUTE);
    assert_eq!(history(&forecaster(&[]), times, 1), 100);
}
