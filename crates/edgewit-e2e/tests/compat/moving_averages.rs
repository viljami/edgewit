//! `moving_avg` with every model, its settings, and the buckets that it foretells.
//! <https://docs.opensearch.org/3.10/aggregations/pipeline/moving-avg/>

use std::fmt::Write;

use insta::assert_snapshot;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    pipeline_aggs::errors,
};

/// The values of the buckets; one of them is empty.
const VALUES: &str = "3 5 9 4 6 11 5 - 8 13 7 9 15 8 11 17 0 2";

/// An index with a document each day and every 10 for each of the [`VALUES`]. No document has the field `none`.
async fn index() -> String {
    let index = unique_name("moving-averages");
    let mappings = json!({"properties": {
        "n": {"type": "integer"}, "v": {"type": "double"}, "d": {"type": "date"}, "none": {"type": "double"},
    }});
    let settings = json!({"number_of_shards": 1, "number_of_replicas": 0});
    put_index(
        &index,
        Some(&json!({"settings": settings, "mappings": mappings})),
    )
    .await;
    let mut bulk = String::new();
    for (at, value) in VALUES.split(' ').enumerate() {
        if let Ok(value) = value.parse::<u32>() {
            let day = format!("2025-01-{:02}T05:00:00Z", at + 1);
            let document = json!({"n": at * 10, "v": value, "d": day});
            writeln!(bulk, "{{\"index\":{{}}}}\n{document}").unwrap();
        }
    }
    ok("POST", &format!("/{index}/_bulk?refresh=true"), Some(&bulk)).await;
    index
}

/// What the buckets of `histogram` show with a `moving_avg` of `options`: a line for each search.
async fn shown(searches: Vec<(Value, Value)>) -> String {
    let index = index().await;
    let mut shown = String::new();
    for (histogram, options) in searches {
        let field = options["of"].as_str().unwrap_or("v").to_owned();
        let mut asked = options.clone();
        asked.as_object_mut().unwrap().remove("of");
        writeln!(shown, "{histogram} {options}").unwrap();
        if asked.get("buckets_path").is_none() {
            asked["buckets_path"] = json!("s");
        }
        let mut around = histogram;
        around["aggs"] = json!({"s": {"max": {"field": field}}, "m": {"moving_avg": asked}});
        let body = json!({"size": 0, "aggs": {"h": around}}).to_string();
        let path = format!("/{index}/_search");
        let (status, answer) = call("POST", &path, Some(&body)).await;
        let line = if status.is_success() {
            buckets(&answer["aggregations"]["h"]["buckets"])
        } else {
            format!("{} {}", status.as_u16(), errors(&answer["error"]))
        };
        writeln!(shown, "  {line}").unwrap();
    }
    delete_index_quietly(&index).await;
    shown
}

/// Each bucket as its key, how many documents it has, and the average.
fn buckets(buckets: &Value) -> String {
    let mut rows: Vec<(Option<&String>, &Value)> = match buckets {
        Value::Object(buckets) => buckets.iter().map(|(key, row)| (Some(key), row)).collect(),
        list => list
            .as_array()
            .unwrap()
            .iter()
            .map(|row| (None, row))
            .collect(),
    };
    if buckets.is_object() {
        rows.sort_by(|(_, a), (_, b)| a["key"].as_f64().partial_cmp(&b["key"].as_f64()).unwrap());
    }
    let row = |(name, row): (Option<&String>, &Value)| {
        let key = row.get("key_as_string").unwrap_or(&row["key"]);
        let name = name.map_or(String::new(), |name| format!("{name}/"));
        let average = match (&row["m"]["value"], &row["m"]["value_as_string"]) {
            (_, Value::String(text)) => text.clone(),
            (Value::Number(number), _) => format!("{:.9}", number.as_f64().unwrap()),
            _ if row.get("m").is_some() => "none".to_owned(),
            _ => "-".to_owned(),
        };
        let has_max = if row.get("s").is_some() { "" } else { " added" };
        format!("{name}{key} ({}) {average}{has_max}", row["doc_count"])
    };
    rows.into_iter().map(row).collect::<Vec<_>>().join("; ")
}

fn numbers(more: &Value) -> Value {
    let mut histogram = json!({"field": "n", "interval": 10});
    let more = more.as_object().unwrap().clone();
    histogram.as_object_mut().unwrap().extend(more);
    json!({"histogram": histogram})
}

/// `options` over the plain histogram.
fn plain(options: Value) -> (Value, Value) {
    (numbers(&json!({})), options)
}

#[tokio::test]
async fn models_smooth_and_foretell() {
    let season = |mut settings: Value, window: u8| {
        settings["period"] = json!(3);
        plain(
            json!({"model": "holt_winters", "window": window, "minimize": false, "predict": 5, "settings": settings}),
        )
    };
    let shown = shown(vec![
        plain(json!({"predict": 2})),
        plain(json!({"predict": 2, "model": "linear", "format": "0.00"})),
        plain(json!({"predict": 2, "model": "ewma", "settings": {"alpha": 1}})),
        plain(json!({"model": "holt"})),
        plain(
            json!({"model": "holt", "settings": {"alpha": 0.5, "beta": 0.7}, "predict": 4, "window": 3}),
        ),
        season(json!({}), 6),
        season(json!({"type": "mult"}), 7),
        season(json!({"type": "mult", "pad": false}), 7),
        season(
            json!({"type": "add", "pad": true, "alpha": 0.1, "beta": 0.9, "gamma": 1}),
            7,
        ),
        // Too few values to fit anything to them.
        plain(json!({"model": "holt_winters", "window": 12, "settings": {"period": 2}})),
        plain(json!({"settings": {"alpha": 7, "zz": 3}, "predict": 1.9, "window": 2.9})),
        plain(json!({"buckets_path": ["s", "_count"], "window": 1})),
    ])
    .await;
    assert_snapshot!("models_of_moving_averages", shown);
}

#[tokio::test]
async fn the_buckets_to_come_have_keys() {
    let days = |more: &Value| {
        let mut histogram = json!({"field": "d"});
        let more = more.as_object().unwrap().clone();
        histogram.as_object_mut().unwrap().extend(more);
        json!({"date_histogram": histogram})
    };
    let auto = |buckets: u8| json!({"auto_date_histogram": {"field": "d", "buckets": buckets}});
    let later = json!({"extended_bounds": {"min": 0, "max": 200}});
    let two = json!({"predict": 2});
    let shown = shown(vec![
        (days(&json!({"calendar_interval": "day"})), two.clone()),
        (
            days(&json!({
                "calendar_interval": "day", "format": "dd.MM.", "keyed": true, "time_zone": "+02:00",
            })),
            two.clone(),
        ),
        (
            days(&json!({"fixed_interval": "12h", "offset": "1h"})),
            two.clone(),
        ),
        (days(&json!({"calendar_interval": "month"})), two.clone()),
        (auto(5), two.clone()),
        (auto(50), two.clone()),
        (
            numbers(&json!({"keyed": true, "offset": 3})),
            two.clone(),
        ),
        (numbers(&json!({"order": {"_key": "desc"}})), two.clone()),
        (
            numbers(&json!({"order": {"_key": "desc"}, "keyed": true})),
            json!({}),
        ),
        (numbers(&later), two.clone()),
        (numbers(&later), json!({"predict": 5})),
        (
            numbers(&later),
            json!({"predict": 2, "gap_policy": "insert_zeros"}),
        ),
        (numbers(&json!({})), json!({"predict": 2, "of": "none"})),
        (
            days(&json!({"calendar_interval": "day"})),
            json!({"predict": 20, "of": "none", "model": "holt"}),
        ),
        (
            json!({"histogram": {"field": "none", "interval": 1}}),
            two,
        ),
    ])
    .await;
    assert_snapshot!("buckets_that_moving_averages_foretell", shown);
}

#[tokio::test]
async fn what_does_not_fit_is_refused() {
    let of = |model: &str, settings: Value| plain(json!({"model": model, "settings": settings}));
    let season = |settings: Value| of("holt_winters", settings);
    let never = |period: i32, window: u8| {
        plain(
            json!({"model": "holt_winters", "minimize": false, "window": window, "settings": {"period": period}, "predict": 1}),
        )
    };
    let shown = shown(vec![
        plain(json!({"predict": 0})),
        plain(json!({"predict": "2"})),
        plain(json!({"predict": null})),
        plain(json!({"window": 0})),
        plain(json!({"minimize": 1})),
        plain(json!({"settings": 3})),
        plain(json!({"zz": true})),
        plain(json!({"zz": {}})),
        plain(json!({"model": "zz"})),
        plain(json!({"minimize": true})),
        plain(json!({"minimize": true, "model": "linear"})),
        of("simple", json!({"alpha": 0.3})),
        of("ewma", json!({"alpha": 7})),
        of("ewma", json!({"alpha": "0.5"})),
        of("ewma", json!({"alpha": null})),
        of("ewma", json!({"alpha": [1]})),
        of("ewma", json!({"alpha": {"a": 1}})),
        of("holt", json!({"gamma": 0.5})),
        of("holt", json!({"beta": -0.5})),
        season(json!({"period": "3"})),
        season(json!({"type": "zz"})),
        season(json!({"type": 3})),
        season(json!({"pad": "true"})),
        season(json!({"period": 3})),
        never(9, 60),
        never(0, 5),
        never(-1, 5),
    ])
    .await;
    assert_snapshot!("refused_moving_averages", shown);
}
