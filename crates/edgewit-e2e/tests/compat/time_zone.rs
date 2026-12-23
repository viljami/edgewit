//! `time_zone` in a `range`, a `query_string` and a `date_range`: a date without an offset is a local time in it, and
//! date math adds and rounds local days. Clocks in Helsinki go from 03:00 to 04:00 on 2026-03-29 (01:00Z).
//! <https://docs.opensearch.org/3.10/query-dsl/term/range/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
};

/// The dates of the documents, which are their ids too.
const DATES: [&str; 9] = [
    "2026-03-25T21:30Z",
    "2026-03-25T22:30Z",
    "2026-03-26T00:30Z",
    "2026-03-26T06:30Z",
    "2026-03-26T21:30Z",
    "2026-03-26T22:30Z",
    "2026-03-29T01:15Z",
    "2026-03-29T21:30Z",
    "2026-10-25T00:30Z",
];

/// The answer to `body` over one document for each of [`DATES`], in `d`, and one with numbers and flags instead.
async fn search(body: &Value) -> (StatusCode, Value) {
    let index = unique_name("time-zone");
    let mappings = json!({"mappings": {"properties": {
        "d": {"type": "date"}, "n": {"type": "integer"}, "k": {"type": "keyword"},
        "yes": {"type": "boolean"}, "no": {"type": "boolean"},
    }}});
    let created = put_index(&index, Some(&mappings)).await;
    assert_eq!(created.status(), StatusCode::OK);
    let mut lines = vec![
        json!({"index": {"_id": "none"}}).to_string(),
        json!({"n": 5, "k": "2026", "yes": true, "no": false}).to_string(),
    ];
    for date in DATES {
        lines.push(json!({"index": {"_id": date}}).to_string());
        lines.push(json!({"d": date}).to_string());
    }
    let lines = lines.join("\n") + "\n";
    let (status, answer) = call(
        "POST",
        &format!("/{index}/_bulk?refresh=true"),
        Some(&lines),
    )
    .await;
    assert_eq!(
        (status, &answer["errors"]),
        (StatusCode::OK, &json!(false)),
        "{answer}"
    );
    let path = format!("/{index}/_search");
    let answer = call("POST", &path, Some(&body.to_string())).await;
    delete_index_quietly(&index).await;
    answer
}

/// The sorted ids of the hits of `query`.
async fn found(query: &Value) -> Vec<String> {
    let (status, answer) = search(&json!({"query": query})).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let hits = answer["hits"]["hits"].as_array().unwrap();
    let mut ids: Vec<String> = hits
        .iter()
        .map(|hit| hit["_id"].as_str().unwrap().to_owned())
        .collect();
    ids.sort_unstable();
    ids
}

#[rstest]
#[case::an_offset(json!({"gte": "2026-03-26", "lt": "2026-03-27", "time_zone": "+02:00"}), &DATES[1..5])]
#[case::a_name(json!({"gte": "2026-03-26", "lt": "2026-03-27", "time_zone": "Europe/Helsinki"}), &DATES[1..5])]
#[case::west_of_utc(json!({"gte": "2026-03-26", "lt": "2026-03-27", "time_zone": "-05:30"}), &DATES[3..6])]
#[case::to_the_end_of_the_day(json!({"gt": "2026-03-25", "lte": "2026-03-26", "time_zone": "+02:00"}), &DATES[1..5])]
#[case::a_date_with_an_offset_keeps_it(
    json!({"gte": "2026-03-26T00:00Z", "lt": "2026-03-27T00:00+00:00", "time_zone": "-05:30"}), &DATES[2..6]
)]
#[case::milliseconds_are_local_too(json!({"gte": 1_774_483_200_000_i64, "time_zone": "-05:30"}), &DATES[3..])]
#[case::a_format(json!({"gte": "26/03/2026", "format": "dd/MM/yyyy", "time_zone": "+02:00"}), &DATES[1..])]
#[case::a_day_of_23_hours(
    json!({"gte": "2026-03-29||+1d", "time_zone": "Europe/Helsinki"}), &DATES[7..]
)]
#[case::rounding_to_a_local_day(
    json!({"gte": "2026-03-26T00:30Z||/d", "lte": "2026-03-26T00:30Z||/d", "time_zone": "Europe/Helsinki"}),
    &DATES[1..5]
)]
#[case::a_time_the_clocks_skip(
    // 03:30 is read as 04:30, which is 01:30Z.
    json!({"gte": "2026-03-29T03:30", "time_zone": "Europe/Helsinki"}), &DATES[7..]
)]
#[case::a_time_the_clocks_repeat(
    // 01:30 comes at 00:30Z and at 01:30Z; the one nearer to UTC counts.
    json!({"gte": "2026-10-25T01:30", "time_zone": "Europe/London"}), &[]
)]
#[case::no_bounds(json!({"gte": null, "time_zone": "+02:00"}), &DATES)]
#[tokio::test]
async fn a_range_of_dates_reads_local_times(#[case] bounds: Value, #[case] expected: &[&str]) {
    assert_eq!(found(&json!({"range": {"d": bounds}})).await, expected);
}

#[rstest]
#[case::a_number("n", json!({"gte": 5, "time_zone": "+02:00"}))]
#[case::a_keyword("k", json!({"gte": "2026", "time_zone": "Europe/Helsinki"}))]
#[tokio::test]
async fn other_fields_ignore_it(#[case] field: &str, #[case] bounds: Value) {
    assert_eq!(found(&json!({"range": {field: bounds}})).await, ["none"]);
}

#[rstest]
#[case::a_name("bogus", "Unknown time-zone ID: bogus")]
#[case::hours(
    "+19:00",
    "Zone offset hours not in valid range: value 19 is not in the range -18 to 18"
)]
#[case::nothing("", "Invalid ID for ZoneOffset, invalid format: ")]
#[tokio::test]
async fn a_zone_that_does_not_exist_fails_the_range(#[case] zone: &str, #[case] reason: &str) {
    let query = json!({"range": {"d": {"gte": "2026-03-26", "time_zone": zone}}});
    let (status, answer) = search(&json!({"query": query})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(answer["error"]["type"], "illegal_argument_exception");
    let shown = answer["error"]["reason"].as_str().unwrap();
    assert!(shown.ends_with(reason), "{shown}");
}

#[rstest]
#[case::a_range(json!({"query": "d:[2026-03-26 TO 2026-03-27}"}), &DATES[3..6])]
#[case::one_side(json!({"query": "d:>2026-03-26"}), &DATES[6..])]
#[case::a_day(json!({"query": "d:2026-03-26"}), &DATES[3..6])]
#[case::a_day_in_a_group(json!({"query": "d:(2026-03-26 OR 2026-03-29)"}), &[&DATES[3..6], &DATES[7..8]].concat())]
#[case::a_day_of_the_default_field(json!({"query": "2026-03-26", "default_field": "d"}), &DATES[3..6])]
#[case::a_quoted_day_is_in_utc(json!({"query": "d:\"2026-03-26\""}), &DATES[2..6])]
#[case::a_day_of_listed_fields_is_in_utc(json!({"query": "2026-03-26", "fields": ["d"]}), &DATES[2..6])]
#[case::a_range_of_listed_fields(json!({"query": "[2026-03-26 TO 2026-03-26]", "fields": ["d"]}), &DATES[3..6])]
#[tokio::test]
async fn a_query_string_reads_local_times(#[case] mut query: Value, #[case] expected: &[&str]) {
    query["time_zone"] = json!("-05:30");
    assert_eq!(found(&json!({"query_string": query})).await, expected);
}

#[rstest]
#[case::a_date_with_an_offset_keeps_it("2026-03-26T00:00Z", "Europe/Helsinki", 1_774_483_200_000.0)]
#[case::rounding_to_a_local_day("2026-03-26T00:30Z||/d", "Europe/Helsinki", 1_774_476_000_000.0)]
#[case::a_time_the_clocks_skip("2026-03-29T03:30", "Europe/Helsinki", 1_774_747_800_000.0)]
#[case::a_time_the_clocks_repeat("2026-10-25T01:30", "Europe/London", 1_792_891_800_000.0)]
#[tokio::test]
async fn a_date_range_reads_local_times(
    #[case] from: &str,
    #[case] zone: &str,
    #[case] expected: f64,
) {
    let ranges =
        json!({"date_range": {"field": "d", "time_zone": zone, "ranges": [{"from": from}]}});
    let (status, answer) = search(&json!({"size": 0, "aggs": {"r": ranges}})).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["aggregations"]["r"]["buckets"][0]["from"], expected);
}

/// A year or a month alone ends with its first day, not with its last.
#[rstest]
#[case::up_to_a_month(json!({"lte": "2026-03"}), &[])]
#[case::after_a_month(json!({"gt": "2026-03"}), &DATES)]
#[case::up_to_a_year(json!({"lte": "2026"}), &[])]
#[case::up_to_a_month_in_a_pattern(json!({"lte": "03/2026", "format": "MM/yyyy"}), &[])]
#[case::up_to_the_rounded_month(json!({"lte": "2026-03||/M"}), &DATES[..8])]
#[tokio::test]
async fn a_year_or_a_month_ends_with_its_first_day(
    #[case] bounds: Value,
    #[case] expected: &[&str],
) {
    assert_eq!(found(&json!({"range": {"d": bounds}})).await, expected);
}

#[rstest]
#[case::from_false("no", json!({"gte": false}), true)]
#[case::after_false("no", json!({"gt": false}), false)]
#[case::true_after_false("yes", json!({"gt": false}), true)]
#[case::after_true("yes", json!({"gt": true}), false)]
#[case::up_to_true("yes", json!({"lte": "true"}), true)]
#[case::before_true("yes", json!({"lt": true}), false)]
#[case::false_before_true("no", json!({"lt": true}), true)]
#[case::no_bounds("no", json!({}), true)]
#[case::nothing_between("no", json!({"gte": true, "lt": false}), false)]
#[tokio::test]
async fn a_range_of_flags_puts_false_first(
    #[case] field: &str,
    #[case] bounds: Value,
    #[case] matches: bool,
) {
    let expected: &[&str] = if matches { &["none"] } else { &[] };
    assert_eq!(found(&json!({"range": {field: bounds}})).await, expected);
}

#[tokio::test]
async fn a_range_of_flags_refuses_other_values() {
    let (status, answer) = search(&json!({"query": {"range": {"yes": {"gte": "maybe"}}}})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    let reason =
        "failed to create query: Can't parse boolean value [maybe], expected [true] or [false]";
    assert_eq!(answer["error"]["root_cause"][0]["reason"], reason);
}
