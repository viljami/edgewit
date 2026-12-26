//! Every letter of a Java date pattern, read and written as OpenSearch 3.10.1 does.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/date/#custom-formats>

use std::fmt::Write as _;

use serde_json::{Map, Value, json};

use crate::{
    call::ok,
    index::{delete_index_quietly, put_index, unique_name},
};

/// Edgewit's own tests hold its patterns against the same lists.
const READ: &str = include_str!("../../../edgewit-core/src/java_time/read.json");
const WRITTEN: &str = include_str!("../../../edgewit-core/src/java_time/write.json");

/// The place of `pattern` in `patterns`, where it is put when it is new.
fn place(patterns: &mut Vec<String>, pattern: &str) -> usize {
    patterns
        .iter()
        .position(|one| one == pattern)
        .unwrap_or_else(|| {
            patterns.push(pattern.to_owned());
            patterns.len() - 1
        })
}

/// One field for each pattern, and one document for each text.
#[tokio::test]
async fn every_letter_is_read() {
    let cases: Vec<(String, String, Option<i64>, Option<i64>)> =
        serde_json::from_str(READ).unwrap();
    let mut patterns = Vec::new();
    let mut bulk = String::new();
    for (pattern, text, ..) in &cases {
        let field = format!("d{}", place(&mut patterns, pattern));
        let _ = writeln!(bulk, "{{\"index\":{{}}}}\n{}", json!({field: text}));
    }
    let fields: Map<String, Value> = patterns
        .iter()
        .enumerate()
        .map(|(at, pattern)| (format!("d{at}"), json!({"type": "date", "format": pattern})))
        .collect();
    let name = unique_name("date-letters");
    let body = json!({
        "settings": {"index.max_docvalue_fields_search": patterns.len()},
        "mappings": {"properties": fields},
    });
    let answer = put_index(&name, Some(&body)).await;
    assert_eq!(answer.status(), 200);
    let written = ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&bulk)).await;
    let search = r#"{"size": 5000, "_source": false,
        "docvalue_fields": [{"field": "d*", "format": "epoch_millis"}]}"#;
    let found = ok("POST", &format!("/{name}/_search"), Some(search)).await;
    delete_index_quietly(&name).await;

    let shown: Map<String, Value> = found["hits"]["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| {
            let mut fields = hit["fields"].as_object().unwrap().values();
            let date = fields.next().unwrap()[0].clone();
            (hit["_id"].as_str().unwrap().to_owned(), date)
        })
        .collect();
    let mut others = String::new();
    for ((pattern, text, start, _), item) in cases.iter().zip(written["items"].as_array().unwrap())
    {
        let date = shown.get(item["index"]["_id"].as_str().unwrap());
        if date.map(|date| date.as_str().unwrap().to_owned()) != start.map(|date| date.to_string())
        {
            let _ = writeln!(others, "{pattern} | {text} | {date:?}, not {start:?}");
        }
    }
    assert!(others.is_empty(), "{others}");
}

/// In UTC with `docvalue_fields`, and in other time zones as the keys of a `date_histogram`.
#[tokio::test]
async fn every_letter_is_written() {
    let cases: Vec<(String, i64, u32, String, String)> = serde_json::from_str(WRITTEN).unwrap();
    let name = unique_name("date-letters-written");
    let fields = json!({"d": {"type": "date"}});
    put_index(&name, Some(&json!({"mappings": {"properties": fields}}))).await;
    let mut bulk = String::new();
    let mut searches = String::new();
    // An offset with seconds and parts of a millisecond are no keys.
    let cases: Vec<_> = cases
        .into_iter()
        .filter(|(_, _, nanos, zone, _)| *nanos == 0 && zone != "+01:02:03")
        .collect();
    for (pattern, millis, _, zone, _) in &cases {
        let _ = writeln!(
            bulk,
            "{{\"index\":{{\"_id\":\"{millis}\"}}}}\n{{\"d\":{millis}}}"
        );
        let mut search = json!({
            "query": {"ids": {"values": [millis.to_string()]}},
            "docvalue_fields": [{"field": "d", "format": pattern}],
        });
        if zone != "Z" {
            search["aggs"] = json!({"d": {"date_histogram": {"field": "d",
                "fixed_interval": "1ms", "format": pattern, "time_zone": zone}}});
        }
        let _ = writeln!(searches, "{{\"index\":\"{name}\"}}\n{search}");
    }
    ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&bulk)).await;
    let answer = ok("POST", "/_msearch", Some(&searches)).await;
    delete_index_quietly(&name).await;

    let mut others = String::new();
    for ((pattern, millis, _, zone, text), found) in
        cases.iter().zip(answer["responses"].as_array().unwrap())
    {
        let shown = if zone == "Z" {
            &found["hits"]["hits"][0]["fields"]["d"][0]
        } else {
            &found["aggregations"]["d"]["buckets"][0]["key_as_string"]
        };
        if shown != text {
            let _ = writeln!(
                others,
                "{pattern} | {millis} | {zone} | {shown}, not {text}"
            );
        }
    }
    assert!(others.is_empty(), "{others}");
}

/// A local time that clocks skip in spring moves on by an hour, and one that they repeat in autumn is the earlier.
#[tokio::test]
async fn an_ingest_date_follows_the_clocks() {
    let mut shown = Vec::new();
    for (zone, time) in [
        ("Europe/Helsinki", "2026-03-29 03:30"),
        ("Europe/Helsinki", "2026-10-25 03:30"),
        ("Europe/London", "2026-10-25 01:30"),
        ("America/New_York", "2026-03-08 02:30"),
    ] {
        let format = "yyyy-MM-dd HH:mm";
        let body = json!({
            "pipeline": {"processors": [
                {"date": {"field": "a", "formats": [format], "timezone": zone}},
                {"date_index_name": {"field": "a", "index_name_prefix": "p-", "date_rounding": "s",
                    "index_name_format": "HH.mm", "date_formats": [format], "timezone": zone}},
            ]},
            "docs": [{"_source": {"a": time}}],
        });
        let answer = ok(
            "POST",
            "/_ingest/pipeline/_simulate",
            Some(&body.to_string()),
        )
        .await;
        let doc = &answer["docs"][0]["doc"];
        shown.push(format!(
            "{} {}",
            doc["_source"]["@timestamp"], doc["_index"]
        ));
    }
    assert_eq!(
        shown,
        [
            r#""2026-03-29T04:30:00.000+03:00" "<p-{04.30||/s{HH.mm|Europe/Helsinki}}>""#,
            r#""2026-10-25T03:30:00.000+03:00" "<p-{03.30||/s{HH.mm|Europe/Helsinki}}>""#,
            r#""2026-10-25T01:30:00.000+01:00" "<p-{01.30||/s{HH.mm|Europe/London}}>""#,
            r#""2026-03-08T03:30:00.000-04:00" "<p-{03.30||/s{HH.mm|America/New_York}}>""#,
        ]
    );
}
