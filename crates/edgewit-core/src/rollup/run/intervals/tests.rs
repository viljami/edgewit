use rstest::rstest;
use serde_json::{Value, json};

use super::check;
use crate::{catalog::IndexMeta, rollup::Job};

fn dates(interval: &str) -> Value {
    let (kind, interval) = interval.split_once(' ').unwrap();
    json!([{"date_histogram": {"source_field": "t", (format!("{kind}_interval")): interval}}])
}

/// Whether a job by `target` can read the buckets that jobs by `sources` made: the first interval that is in the way.
fn in_the_way(sources: &[&str], target: &str) -> Option<String> {
    let mut index = IndexMeta::new("hourly").unwrap();
    let made = sources.iter().enumerate();
    let made: serde_json::Map<String, Value> = made
        .map(|(at, source)| (format!("job-{at}"), json!({"dimensions": dates(source)})))
        .collect();
    index.mappings.meta = Some(json!({ "rollups": made }));
    let job = json!({"rollup": {
        "source_index": "hourly", "target_index": "wider", "description": "", "page_size": 10,
        "schedule": {"interval": {"period": 1, "unit": "Minutes", "start_time": 1}},
        "dimensions": dates(target), "metrics": []
    }});
    let job = Job::parse("wider", job.to_string().as_bytes(), 0).unwrap();
    check(&index, &job).err()
}

/// OpenSearch 3.10.1's answers, but for days into months, which it refuses.
#[rstest]
#[case::twice("fixed 1h", "fixed 2h")]
#[case::days_of_hours("fixed 1h", "calendar 1d")]
#[case::weeks_of_days("calendar 1d", "calendar 1w")]
#[case::thirty_days("calendar 1d", "fixed 30d")]
#[case::quarters_of_months("calendar 1M", "calendar 1q")]
#[case::years_of_months("calendar month", "calendar 1y")]
#[case::months_of_days("calendar 1d", "calendar 1M")]
#[case::years_of_hours("fixed 6h", "calendar year")]
fn buckets_fill_wider_ones(#[case] source: &str, #[case] target: &str) {
    assert_eq!(in_the_way(&[source], target), None);
}

#[rstest]
#[case::the_same("fixed 1h", "fixed 1h")]
#[case::the_same_in_minutes("fixed 1h", "fixed 60m")]
#[case::the_same_day("calendar 1d", "fixed 24h")]
#[case::uneven("fixed 1h", "fixed 90m")]
#[case::narrower("calendar 1d", "fixed 1h")]
#[case::sixty_days_of_months("calendar 1M", "fixed 60d")]
#[case::the_same_month("calendar 1M", "calendar month")]
#[case::months_of_quarters("calendar 1q", "calendar 1M")]
#[case::months_of_weeks("calendar 1w", "calendar 1M")]
#[case::months_of_five_hours("fixed 5h", "calendar 1M")]
fn others_are_refused(#[case] source: &str, #[case] target: &str) {
    let given = |interval: &str| interval.split_once(' ').unwrap().1.to_owned();
    let expected = format!(
        "Target interval [{}] must be an exact multiple of source interval [{}]",
        given(target),
        given(source)
    );
    assert_eq!(in_the_way(&[source], target), Some(expected));
}

#[test]
fn every_job_of_the_source_must_fit() {
    let sources = ["fixed 1h", "calendar 1d"];
    let expected = "Target interval [12h] must be an exact multiple of source interval [1d]";
    assert_eq!(in_the_way(&sources, "fixed 12h").unwrap(), expected);
    assert_eq!(in_the_way(&sources, "fixed 2d"), None);
}
