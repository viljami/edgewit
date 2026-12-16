use super::{START_MS, month, months_between, reading};

const DAY_MS: i64 = 86_400_000;

#[test]
fn month_names_the_utc_calendar_month() {
    for (millis, expected) in [
        (START_MS, "2025-01"),
        (START_MS + 31 * DAY_MS - 1, "2025-01"),
        (START_MS + 31 * DAY_MS, "2025-02"),
        (START_MS + 59 * DAY_MS, "2025-03"),
        (START_MS + 365 * DAY_MS, "2026-01"),
        (951_782_400_000, "2000-02"),
    ] {
        assert_eq!(month(millis), expected, "{millis}");
    }
}

#[test]
fn months_between_lists_each_month_touched_once() {
    let end = START_MS + 365 * DAY_MS;
    let all = months_between(START_MS, end);
    assert_eq!(all.len(), 12);
    assert_eq!(all.first().map(String::as_str), Some("2025-01"));
    assert_eq!(all.last().map(String::as_str), Some("2025-12"));
    assert_eq!(months_between(end - DAY_MS, end), ["2025-12"]);
    assert_eq!(
        months_between(end - 40 * DAY_MS, end),
        ["2025-11", "2025-12"]
    );
}

#[test]
fn readings_go_round_the_sensors_in_time_order() {
    let (first, source) = reading(0, 3, 60_000);
    assert_eq!(first, START_MS);
    let value: serde_json::Value = serde_json::from_str(&source).unwrap();
    assert_eq!(value["sensorMac"], "AA:BB:CC:DD:EE:00");
    assert_eq!(value["@timestamp"], START_MS);
    assert_eq!(reading(2, 3, 60_000).0, START_MS);
    assert_eq!(reading(3, 3, 60_000).0, START_MS + 60_000);
    assert_eq!(
        reading(3, 3, 60_000),
        reading(3, 3, 60_000),
        "deterministic"
    );
}
