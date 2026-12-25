//! What each source of a `composite` reads in `after`, as OpenSearch 3.10.1 does.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/composite/>

use std::fmt::Write;

use insta::assert_json_snapshot;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// One document a day, from the 30th of January 2024 to the 2nd of February.
async fn days() -> String {
    let name = unique_name("composite-after");
    let mappings = json!({"properties": {
        "k": {"type": "keyword"}, "l": {"type": "long"}, "d": {"type": "double"}, "u": {"type": "unsigned_long"},
        "b": {"type": "boolean"}, "ip": {"type": "ip"}, "at": {"type": "date"}, "nanos": {"type": "date_nanos"},
    }});
    let index = json!({"settings": {"number_of_shards": 1}, "mappings": mappings});
    put_index(&name, Some(&index)).await;
    let mut lines = String::new();
    let days = ["2024-01-30", "2024-01-31", "2024-02-01", "2024-02-02"];
    for (n, day) in days.iter().enumerate() {
        let document = json!({
            "k": format!("a{n}"), "l": n, "d": n, "u": n, "b": n % 2 == 0, "ip": format!("10.0.0.{n}"), "at": day, "nanos": day,
        });
        writeln!(lines, "{{\"index\":{{}}}}\n{document}").unwrap();
    }
    ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&lines)).await;
    name
}

/// The page of `size` buckets of `source` after `after`, or the reason why there is none.
async fn page(name: &str, source: &Value, size: usize, after: Option<&Value>) -> Value {
    let mut composite = json!({"size": size, "sources": [{"s": source}]});
    if let Some(after) = after {
        composite["after"] = json!({ "s": after });
    }
    let body = json!({"size": 0, "aggs": {"c": {"composite": composite}}}).to_string();
    let (status, answer) = call("POST", &format!("/{name}/_search"), Some(&body)).await;
    if status != 200 {
        let cause = &answer["error"]["root_cause"][0];
        return format!("{status} {}: {}", cause["type"], cause["reason"]).into();
    }
    let buckets = answer["aggregations"]["c"]["buckets"].as_array().unwrap();
    let keys = buckets.iter().map(|bucket| bucket["key"]["s"].clone());
    keys.collect()
}

#[tokio::test]
async fn values_of_every_type() {
    let name = days().await;
    let terms = |field| json!({"terms": {"field": field}});
    let day = |more: Value| {
        let mut days = json!({"field": "at", "calendar_interval": "day"});
        for (parameter, value) in more.as_object().unwrap() {
            days[parameter] = value.clone();
        }
        json!({ "date_histogram": days })
    };
    let sources = [
        ("keyword", terms("k")),
        ("long", terms("l")),
        ("double", terms("d")),
        ("unsigned_long", terms("u")),
        ("boolean", terms("b")),
        ("ip", terms("ip")),
        ("date", terms("at")),
        ("unmapped", terms("none")),
        (
            "histogram",
            json!({"histogram": {"field": "l", "interval": 1}}),
        ),
        ("days", day(json!({}))),
        ("days in a format", day(json!({"format": "yyyy-MM-dd"}))),
        (
            "keyword or missing",
            json!({"terms": {"field": "k", "missing_bucket": true}}),
        ),
    ];
    let values = [
        json!("a1"),
        json!(1),
        json!("1"),
        json!(1.5),
        json!("1.5"),
        json!(-1),
        json!(true),
        json!("true"),
        json!("10.0.0.1"),
        json!("2024-01-31"),
        json!("2024/01/31"),
        json!("now"),
        json!(""),
        json!(null),
        json!([1]),
        json!({"a": 1}),
    ];
    let mut all = Map::new();
    for (kind, source) in &sources {
        for value in &values {
            let found = page(&name, source, 10, Some(value)).await;
            all.insert(format!("{kind} after {value}"), found);
        }
    }
    delete_index_quietly(&name).await;
    assert_json_snapshot!(all);
}

/// The order is that of the dates, whatever the format makes of them.
#[tokio::test]
async fn pages_of_dates_in_a_format() {
    let name = days().await;
    let mut all = Map::new();
    for (field, format, order, zone) in [
        ("at", "dd.MM.yyyy", "asc", "UTC"),
        ("nanos", "dd.MM.yyyy", "asc", "UTC"),
        ("at", "dd.MM.yyyy HH:mm", "asc", "+02:00"),
    ] {
        let days = json!({
            "field": field, "calendar_interval": "day", "format": format, "order": order, "time_zone": zone,
        });
        let source = json!({ "date_histogram": days });
        let mut pages = vec![page(&name, &source, 3, None).await];
        let last = pages[0].as_array().unwrap().last().cloned();
        pages.push(page(&name, &source, 3, last.as_ref()).await);
        all.insert(format!("{field} {format} {order} {zone}"), pages.into());
    }
    delete_index_quietly(&name).await;
    assert_json_snapshot!(all);
}
