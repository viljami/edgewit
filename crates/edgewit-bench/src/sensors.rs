//! The other workload of `compare` (`--readings N`, #140): what a house full of sensors sends, and what its dashboard
//! asks. 20 sensors report every 20 seconds, so 30 days from 2025-01-01 are 2,592,000 readings of twelve fields, like those of
//! Ruuvi tags. They are generated: reading `n` is always the same.

use serde_json::{Map, Value, json};

use crate::workload::{Search, search};

const SENSORS: u64 = 20;
const EVERY_SECS: u64 = 20;
/// 2025-01-01T00:00:00Z, in seconds since the epoch.
const START: u64 = 1_735_689_600;
/// Where the searches look back from: the end of the 30 days.
const END: &str = "2025-01-31T00:00:00Z";

const KEYWORDS: [&str; 2] = ["mac", "room"];
const DOUBLES: [&str; 6] = [
    "temperature",
    "humidity",
    "acceleration_x",
    "acceleration_y",
    "acceleration_z",
    "battery",
];
const LONGS: [&str; 4] = ["pressure", "rssi", "movements", "sequence"];

/// The type of each field but `@timestamp`: `keyword`, `double` and `long` in the words of a server.
fn fields([keyword, double, long]: [&Value; 3]) -> impl Iterator<Item = (&'static str, Value)> {
    let of = |names: &'static [&'static str], kind: &Value| {
        let kind = kind.clone();
        names.iter().map(move |name| (*name, kind.clone()))
    };
    of(&KEYWORDS, keyword)
        .chain(of(&DOUBLES, double))
        .chain(of(&LONGS, long))
}

/// The `properties` of an OpenSearch-style mapping.
pub fn properties() -> Value {
    let kinds = ["keyword", "double", "long"].map(|kind| json!({"type": kind}));
    let mut properties: Map<String, Value> = fields(kinds.each_ref())
        .map(|(name, kind)| (name.to_owned(), kind))
        .collect();
    properties.insert(
        "@timestamp".to_owned(),
        json!({"type": "date", "format": "strict_date_optional_time||epoch_second"}),
    );
    Value::Object(properties)
}

/// Quickwit's `field_mappings`, but for `@timestamp`.
pub fn field_mappings() -> Vec<Value> {
    let kinds = [
        json!({"type": "text", "tokenizer": "raw", "fast": true}),
        json!({"type": "f64", "fast": true}),
        json!({"type": "i64", "fast": true}),
    ];
    fields(kinds.each_ref())
        .map(|(name, mut mapping)| {
            mapping["name"] = name.into();
            mapping
        })
        .collect()
}

/// A number from 0 to 1 that looks random but is always that of `seed` (the finalizer of `SplitMix64`).
fn noise(seed: u64) -> f64 {
    let mut mixed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    let top = u32::try_from((mixed ^ (mixed >> 31)) >> 32).unwrap_or(0);
    f64::from(top) / f64::from(u32::MAX)
}

fn rounded(value: f64, places: i32) -> f64 {
    let scale = 10_f64.powi(places);
    (value * scale).round() / scale
}

/// Reading `n`, as one line of JSON.
pub fn document(n: u64) -> String {
    let (step, sensor) = (n / SENSORS, n % SENSORS);
    let phase = f64::from(u32::try_from(sensor).unwrap_or(0));
    let days = f64::from(u32::try_from(step * EVERY_SECS).unwrap_or(0)) / 86_400.0;
    let daily = (days * std::f64::consts::TAU + phase).sin();
    let noise = |field: u64| noise(n * 16 + field);
    // `as` would be a lossy cast: the text of a whole number is exact.
    let long = |value: f64| -> i64 { format!("{value:.0}").parse().unwrap_or(0) };
    json!({
        "@timestamp": START + step * EVERY_SECS,
        "mac": format!("C0:FF:EE:00:00:{sensor:02X}"),
        "room": format!("room-{}", sensor / 2),
        "temperature": rounded(20.0 + phase / 4.0 + 3.0 * daily + 0.2 * noise(0), 2),
        "humidity": rounded(45.0 - 8.0 * daily + noise(1), 2),
        "acceleration_x": rounded(0.02 * noise(2), 3),
        "acceleration_y": rounded(0.02 * noise(3), 3),
        "acceleration_z": rounded(1.0 + 0.02 * noise(4), 3),
        "battery": rounded(3.0 - days / 300.0 + 0.01 * noise(5), 3),
        "pressure": long(101_300.0 + 900.0 * (days / 5.0).sin() + 10.0 * noise(6)),
        "rssi": long(-60.0 - phase - 15.0 * noise(7)),
        "movements": step / 500 % 256,
        "sequence": step % 65_536,
    })
    .to_string()
}

/// The searches of a dashboard: each sensor's average, lowest and highest temperature over time, for longer and longer
/// windows, one sensor alone, the rooms, and the latest readings.
pub fn searches() -> Vec<Search> {
    let since = |from: &str| json!({"range": {"@timestamp": {"gte": from, "lt": END}}});
    let over_time = |every: &str| {
        json!({
            "date_histogram": {"field": "@timestamp", "fixed_interval": every},
            "aggs": {
                "avg": {"avg": {"field": "temperature"}},
                "min": {"min": {"field": "temperature"}},
                "max": {"max": {"field": "temperature"}}
            }
        })
    };
    let each_sensor = |name, from, every| {
        let sensors =
            json!({"terms": {"field": "mac", "size": 20}, "aggs": {"over_time": over_time(every)}});
        search(
            name,
            json!({"size": 0, "query": since(from), "aggs": {"sensors": sensors}}),
        )
    };
    let day = "2025-01-30T00:00:00Z";
    let one = json!({"term": {"mac": {"value": "C0:FF:EE:00:00:07"}}});
    vec![
        each_sensor("sensors-last-hour", "2025-01-30T23:00:00Z", "1m"),
        each_sensor("sensors-last-day", day, "15m"),
        each_sensor("sensors-last-week", "2025-01-24T00:00:00Z", "1h"),
        each_sensor("sensors-last-month", "2025-01-01T00:00:00Z", "6h"),
        search(
            "one-sensor-last-day",
            json!({"size": 0, "query": {"bool": {"filter": [one, since(day)]}}, "aggs": {"over_time": over_time("15m")}}),
        ),
        search(
            "rooms-last-day",
            json!({"size": 0, "query": since(day), "aggs": {"rooms": {
                "terms": {"field": "room", "size": 10}, "aggs": {"humidity": {"avg": {"field": "humidity"}}}
            }}}),
        ),
        search(
            "latest-readings",
            json!({"size": 20, "sort": [{"@timestamp": "desc"}]}),
        ),
        search(
            "warm-readings",
            json!({"query": {"range": {"temperature": {"gte": 27}}}, "sort": [{"@timestamp": "desc"}]}),
        ),
    ]
}

#[cfg(test)]
mod tests;
