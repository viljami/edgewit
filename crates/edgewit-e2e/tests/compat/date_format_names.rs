//! OpenSearch's built-in date formats, by name, as 3.10.1 reads and writes them (ADR 0179).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/date/#built-in-formats>

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

const NAMES: [&str; 83] = [
    "basic_date",
    "basic_date_time",
    "basic_date_time_no_millis",
    "basic_ordinal_date",
    "basic_ordinal_date_time",
    "basic_ordinal_date_time_no_millis",
    "basic_t_time",
    "basic_t_time_no_millis",
    "basic_time",
    "basic_time_no_millis",
    "basic_week_date",
    "basic_week_date_time",
    "basic_week_date_time_no_millis",
    "date",
    "date_hour",
    "date_hour_minute",
    "date_hour_minute_second",
    "date_hour_minute_second_fraction",
    "date_hour_minute_second_millis",
    "date_optional_time",
    "date_time",
    "date_time_no_millis",
    "epoch_micros",
    "epoch_millis",
    "epoch_second",
    "hour",
    "hour_minute",
    "hour_minute_second",
    "hour_minute_second_fraction",
    "hour_minute_second_millis",
    "iso8601",
    "ordinal_date",
    "ordinal_date_time",
    "ordinal_date_time_no_millis",
    "rfc3339_lenient",
    "strict_basic_week_date",
    "strict_basic_week_date_time",
    "strict_basic_week_date_time_no_millis",
    "strict_date",
    "strict_date_hour",
    "strict_date_hour_minute",
    "strict_date_hour_minute_second",
    "strict_date_hour_minute_second_fraction",
    "strict_date_hour_minute_second_millis",
    "strict_date_optional_time",
    "strict_date_optional_time_nanos",
    "strict_date_time",
    "strict_date_time_no_millis",
    "strict_hour",
    "strict_hour_minute",
    "strict_hour_minute_second",
    "strict_hour_minute_second_fraction",
    "strict_hour_minute_second_millis",
    "strict_ordinal_date",
    "strict_ordinal_date_time",
    "strict_ordinal_date_time_no_millis",
    "strict_t_time",
    "strict_t_time_no_millis",
    "strict_time",
    "strict_time_no_millis",
    "strict_week_date",
    "strict_week_date_time",
    "strict_week_date_time_no_millis",
    "strict_weekyear",
    "strict_weekyear_week",
    "strict_weekyear_week_day",
    "strict_year",
    "strict_year_month",
    "strict_year_month_day",
    "t_time",
    "t_time_no_millis",
    "time",
    "time_no_millis",
    "week_date",
    "week_date_time",
    "week_date_time_no_millis",
    "week_year",
    "weekyear",
    "weekyear_week",
    "weekyear_week_day",
    "year",
    "year_month",
    "year_month_day",
];

/// An index with a date field for each of [`NAMES`], in its format, that skips what the format does not read.
async fn index() -> String {
    let name = unique_name("date-format-names");
    let fields: Map<String, Value> = NAMES
        .iter()
        .map(|format| {
            let field = json!({"type": "date", "format": format, "ignore_malformed": true});
            ((*format).to_owned(), field)
        })
        .collect();
    let body = json!({
        "settings": {"number_of_shards": 1},
        "mappings": {"properties": fields},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    name
}

/// Writes `text` to every field, and gives those that read it with the milliseconds they read.
async fn read_by_all(index: &str, text: &str) -> Value {
    let document: Map<String, Value> = NAMES
        .iter()
        .map(|name| ((*name).to_owned(), text.into()))
        .collect();
    let path = format!("/{index}/_doc/1?refresh=true");
    let (status, answer) = call("PUT", &path, Some(&json!(document).to_string())).await;
    assert!(status.is_success(), "{answer}");
    let fields: Vec<Value> = NAMES
        .iter()
        .map(|name| json!({"field": name, "format": "epoch_millis"}))
        .collect();
    let shown = json!({"_source": false, "docvalue_fields": fields});
    let path = format!("/{index}/_search");
    let found = ok("POST", &path, Some(&shown.to_string())).await;
    found["hits"]["hits"][0]["fields"]
        .as_object()
        .map_or_else(Map::new, |fields| {
            fields
                .iter()
                .map(|(name, values)| (name.clone(), values[0].clone()))
                .collect()
        })
        .into()
}

#[rstest]
#[case::dates("dates", &[
    "2020", "2020-02", "2020-02-03", "2020-2-3", "20200203", "+12020-01-02", "-0044-03-15",
    "2020-02-31", "2020-02-30", "2020-034", "2020-34", "2020034", "2020-366", "2021-366",
])]
#[case::weeks("weeks", &[
    "2020-W06-3", "2020-w06-3", "2020-W6-3", "2020-W53-1", "2021-W53-1", "2020-W06", "2020-W6",
    "2021-W53", "2020W063", "2020W63",
])]
#[case::times("times", &[
    "10", "1", "10:20", "1:2", "10:20:30", "1:2:3", "10:20:30.5", "10:20:30.123456789", "24",
    "10:20:30Z", "10:20:30.5Z", "102030Z", "102030.5+02:00", "T10:20:30Z", "T10:20:30.5+0200",
    "T102030Z", "T102030.5Z",
])]
#[case::dates_and_times("dates_and_times", &[
    "2020-02-03T10", "2020-2-3T1", "2020-02-03T10:20", "2020-02-03T10:20:30", "2020-2-3T1:2:3",
    "2020-02-03T10:20:30.5", "2020-02-03T10:20:30,5", "2020-02-03T24", "2020-02-31T10",
    "2020-02-03T10Z", "2020-02-03T10:20Z", "2020-02-03T10:20:30Z", "2020-02-03T10:20:30.5Z",
    "20200203T102030Z", "20200203T102030.5Z", "2020-034T10:20:30Z", "2020-034T10:20:30.5Z",
    "2020034T102030Z", "2020034T102030.5Z", "2020-W06-3T10:20:30Z", "2020-W06-3T10:20:30.5Z",
    "2020W063T102030Z", "2020W063T102030.5Z",
])]
#[case::zones("zones", &[
    "2020-02-03T10:20:30.5+02", "2020-02-03T10:20:30.5+0200", "2020-02-03T10:20:30.5-05:30",
    "2020-02-03T10:20:30.5+02:00:30", "2020-02-03T10:20:30.5Europe/Helsinki",
    "2020-02-03T10:20:30.5UTC", "2020-02-03T10:20:30.5UTC+02:00", "2020-02-03T10:20:30.5UTC+2",
    "2020-02-03T10:20:30.5z", "2020-02-03T10:20:30.5+18:00", "2020-02-03T10:20:30.5+19:00",
])]
#[case::epochs("epochs", &[
    "1580725230", "1580725230123", "1580725230.5", "1580725230123.5", "1580725230123456", "-1.5", "5.",
])]
#[tokio::test]
async fn texts_are_read_by_the_same_formats(#[case] test: &str, #[case] texts: &[&str]) {
    let index = index().await;
    let mut shown = Map::new();
    for text in texts {
        shown.insert((*text).to_owned(), read_by_all(&index, text).await);
    }

    assert_json_snapshot!(format!("texts_are_read_by_the_same_formats@{test}"), shown);
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn dates_are_written_as_the_format_does() {
    let index = unique_name("date-format-names");
    let body = json!({"mappings": {"properties": {"d": {"type": "date"}}}});
    assert_eq!(
        put_index(&index, Some(&body)).await.status(),
        StatusCode::OK
    );
    let documents =
        "{\"index\":{}}\n{\"d\":1580725230123}\n{\"index\":{}}\n{\"d\":\"1969-12-28T13:14:15Z\"}\n";
    ok(
        "POST",
        &format!("/{index}/_bulk?refresh=true"),
        Some(documents),
    )
    .await;
    let mut shown = Map::new();
    for name in NAMES {
        let body = json!({"docvalue_fields": [{"field": "d", "format": name}], "sort": ["d"], "_source": false});
        let path = format!("/{index}/_search");
        let found = ok("POST", &path, Some(&body.to_string())).await;
        let hits = &found["hits"]["hits"];
        let texts = json!([hits[0]["fields"]["d"][0], hits[1]["fields"]["d"][0]]);
        shown.insert(name.to_owned(), texts);
    }

    assert_json_snapshot!(shown);
    delete_index_quietly(&index).await;
}

/// The upper end of a range takes in the whole day, hour or second that a text names.
#[rstest]
#[case::day("basic_date", "20200203", 2)]
#[case::last_day("date", "2020-02-31", 3)]
#[case::hour("strict_date_hour", "2020-02-03T10", 2)]
#[case::second("epoch_second", "1580725230", 2)]
#[case::earlier_second("epoch_second", "1580725229", 1)]
#[case::week("weekyear_week", "2020-W05", 1)]
#[case::camel_case("strictDateHourMinuteSecond", "2020-02-03T10:20:30", 2)]
#[tokio::test]
async fn ranges_end_with_what_the_text_names(
    #[case] format: &str,
    #[case] end: &str,
    #[case] expected: u64,
) {
    let index = unique_name("date-format-names");
    let body = json!({"mappings": {"properties": {"d": {"type": "date"}}}});
    assert_eq!(
        put_index(&index, Some(&body)).await.status(),
        StatusCode::OK
    );
    let documents = "{\"index\":{}}\n{\"d\":\"2020-01-01\"}\n{\"index\":{}}\n{\"d\":1580725230123}\n{\"index\":{}}\n{\"d\":\"2020-02-29T23:00:00Z\"}\n";
    ok(
        "POST",
        &format!("/{index}/_bulk?refresh=true"),
        Some(documents),
    )
    .await;
    let body = json!({"query": {"range": {"d": {"lte": end, "format": format}}}});

    let path = format!("/{index}/_search");
    let (status, found) = call("POST", &path, Some(&body.to_string())).await;

    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["hits"]["total"]["value"], expected);
    delete_index_quietly(&index).await;
}
