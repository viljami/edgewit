//! `date_nanos`, dates to the nanosecond, as OpenSearch 3.10.1 answers them (ADR 0180).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/date-nanos/>

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// What the documents have in `n` and `d`, by id.
fn values() -> [(&'static str, Value); 8] {
    [
        ("a", json!("1970-01-01")),
        ("b", json!("2020-02-03")),
        ("c", json!(1_580_725_230_123_i64)),
        ("d", json!("2020-02-03T10:20:30.123456788Z")),
        ("e", json!("2020-02-03T10:20:30.123456789Z")),
        ("f", json!("1580725230123.456789")),
        ("g", json!("2020-02-04T00:30:00.0005+02:00")),
        ("h", json!("2262-04-11T23:47:16.854775807Z")),
    ]
}

/// An index with [`values`] in `n`, a `date_nanos`, and in `d`, a `date`; one document has neither, and one two dates.
async fn index() -> String {
    let name = unique_name("date-nanos");
    let body = json!({
        "settings": {"number_of_shards": 1},
        "mappings": {"properties": {"n": {"type": "date_nanos"}, "d": {"type": "date"}, "k": {"type": "keyword"}}},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let two = json!(["2020-02-03T10:20:30.5Z", "2019-01-01T00:00:00.000000001Z"]);
    let mut lines = String::new();
    for (id, value) in values().into_iter().chain([("i", two), ("j", Value::Null)]) {
        let action = json!({"index": {"_id": id}});
        let source = json!({"k": id, "n": value, "d": value});
        lines.push_str(&[action.to_string(), source.to_string(), String::new()].join("\n"));
    }
    let written = ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&lines)).await;
    assert_eq!(written["errors"], false, "{written}");
    name
}

/// The answer to `body`: the ids of the hits, in order, with what else they show, or the shard's error.
async fn search(index: &str, body: &Value) -> Value {
    let path = format!("/{index}/_search?_source=false&size=20");
    let (_, answer) = call("POST", &path, Some(&body.to_string())).await;
    match answer["hits"]["hits"].as_array() {
        Some(hits) => hits
            .iter()
            .map(|hit| json!([hit["_id"], hit["sort"], hit["fields"]]))
            .collect(),
        None => {
            let cause = &answer["error"]["root_cause"][0];
            json!([cause["type"], cause["reason"]]).to_string().into()
        }
    }
}

#[tokio::test]
async fn queries_compare_nanoseconds() {
    let name = index().await;
    let mut shown = Vec::new();
    let values = [
        json!("2020-02-03"),
        json!("2020-02-03T10:20:30.123Z"),
        json!("2020-02-03T10:20:30.123456788Z"),
        json!("2020-02-03T10:20:30.123456789Z||-1h+1h"),
        json!("2020-02-03T10:20:30.123456789Z||/s"),
        json!(1_580_725_230_123_i64),
        json!("2262-04-11T23:47:16.854775807Z"),
        json!("1969-12-31T23:59:59.9999Z"),
        json!("2262-04-11T23:47:16.854775808Z"),
        json!("3000-01-01T10:20Z"),
        json!("x"),
        json!(true),
    ];
    for value in &values {
        let queries = [
            json!({"term": {"n": value}}),
            json!({"terms": {"n": [value]}}),
            json!({"match": {"n": value}}),
            json!({"range": {"n": {"gt": value}}}),
            json!({"range": {"n": {"gte": value}}}),
            json!({"range": {"n": {"lt": value}}}),
            json!({"range": {"n": {"lte": value}}}),
        ];
        for query in queries {
            let body = json!({"query": query, "sort": ["k"]});
            let mut found = search(&name, &body).await;
            if let Some(hits) = found.as_array_mut() {
                found = hits.iter().map(|hit| hit[0].clone()).collect();
            }
            shown.push(json!({"query": query, "found": found}));
        }
    }
    let others = [
        json!({"range": {"n": {"gte": "03/02/2020", "lte": "03/02/2020", "format": "dd/MM/yyyy"}}}),
        json!({"range": {"n": {"gte": "2020-02-03T12:20:30.123456789", "time_zone": "+02:00"}}}),
        json!({"range": {"n": {}}}),
        json!({"exists": {"field": "n"}}),
        json!({"query_string": {"query": "n:[2020-02-03 TO 2020-02-04}"}}),
        json!({"query_string": {"query": "n:2020-02-03", "time_zone": "+02:00"}}),
        json!({"prefix": {"n": "2020"}}),
    ];
    for query in others {
        let mut found = search(&name, &json!({"query": query, "sort": ["k"]})).await;
        if let Some(hits) = found.as_array_mut() {
            found = hits.iter().map(|hit| hit[0].clone()).collect();
        }
        shown.push(json!({"query": query, "found": found}));
    }

    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn sorts_and_pages_count_nanoseconds() {
    let name = index().await;
    let by = |entry: Value| json!({"sort": [entry, "k"]});
    let mut bodies = vec![
        by(json!({"n": "asc"})),
        by(json!({"n": "desc"})),
        by(json!({"n": {"mode": "max"}})),
        by(json!({"n": {"mode": "avg"}})),
        by(json!({"n": {"missing": "_first"}})),
        by(json!({"n": {"missing": 5}})),
        by(json!({"n": {"missing": "2020-01-01"}})),
        by(json!({"n": {"numeric_type": "date"}})),
        by(json!({"n": {"numeric_type": "date", "order": "desc", "missing": 5}})),
        by(json!({"n": {"numeric_type": "date_nanos"}})),
        by(json!({"n": {"numeric_type": "long"}})),
        by(json!({"n": {"numeric_type": "double"}})),
        by(json!({"d": {"numeric_type": "date_nanos"}})),
        by(json!({"d": {"numeric_type": "date_nanos", "order": "desc", "missing": "_first"}})),
        by(json!({"nope": {"unmapped_type": "date_nanos"}})),
        by(json!({"nope": {"unmapped_type": "date", "numeric_type": "date_nanos"}})),
        json!({"collapse": {"field": "n"}, "sort": ["n"]}),
    ];
    for (field, after) in [
        ("n", json!("2020-02-03T10:20:30.123456788Z")),
        ("n", json!("1580725230123")),
        ("n", json!(1_580_725_230_123_456_788_i64)),
        ("n", json!(1.5)),
        ("n", json!("1969-01-01")),
        ("n", json!("x")),
        ("n", json!("now")),
        ("d", json!("2020-02-03T10:20:30.123Z")),
        ("d", json!(1_580_725_230_123_i64)),
        ("d", json!("x")),
    ] {
        bodies.push(json!({"sort": [field, "k"], "search_after": [after, "d"]}));
    }
    let mut shown = Vec::new();
    for body in bodies {
        let found = search(&name, &body).await;
        shown.push(json!({"body": body, "found": found}));
    }

    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn a_sort_as_nanoseconds_refuses_dates_they_do_not_reach() {
    let name = unique_name("date-nanos-far");
    let body = json!({"mappings": {"properties": {"d": {"type": "date"}}}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let mut shown = Vec::new();
    for date in ["3000-01-01", "1960-01-01"] {
        let source = json!({"d": date}).to_string();
        call(
            "PUT",
            &format!("/{name}/_doc/1?refresh=true"),
            Some(&source),
        )
        .await;
        let sort = json!({"sort": [{"d": {"numeric_type": "date_nanos"}}]});
        shown.push(search(&name, &sort).await);
    }

    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn fields_show_the_digits_their_format_has() {
    let name = index().await;
    let mut shown = Vec::new();
    for format in [
        None,
        Some("strict_date_optional_time_nanos"),
        Some("strict_date_time"),
        Some("date_time"),
        Some("epoch_second"),
        Some("epoch_millis"),
        Some("epoch_micros"),
        Some("yyyy-MM-dd HH:mm:ss.SSSSSSSSS"),
        Some("ss.SSSSS"),
    ] {
        for part in ["docvalue_fields", "fields"] {
            let field = match format {
                Some(format) => json!({"field": "n", "format": format}),
                None => json!("n"),
            };
            let found = search(&name, &json!({"sort": ["k"], part: [field]})).await;
            let found: Vec<&Value> = found
                .as_array()
                .map(|hits| hits.iter().map(|hit| &hit[2]["n"]).collect())
                .unwrap_or_default();
            shown.push(json!({"format": format, "in": part, "found": found}));
        }
    }

    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn aggregations_read_milliseconds() {
    let name = index().await;
    let on = |kind: &str, rest: Value| {
        let mut body = json!({"field": "n"});
        for (key, value) in rest.as_object().into_iter().flatten() {
            body[key] = value.clone();
        }
        json!({kind: body})
    };
    let mut shown = Vec::new();
    for agg in [
        on("min", json!({})),
        on("max", json!({"format": "epoch_second"})),
        on("stats", json!({})),
        on("value_count", json!({})),
        on("cardinality", json!({})),
        on("missing", json!({})),
        on("max", json!({"missing": "2263-01-01"})),
        on("terms", json!({"size": 20})),
        on("terms", json!({"include": ["2020-02-03"]})),
        on(
            "date_histogram",
            json!({"calendar_interval": "year", "min_doc_count": 1}),
        ),
        on(
            "date_histogram",
            json!({"fixed_interval": "1d", "min_doc_count": 1, "time_zone": "Europe/Helsinki"}),
        ),
        on(
            "date_range",
            json!({"ranges": [{"from": "2020-02-03T10:20:30.123456789Z"}, {"to": "2020-02-03"}]}),
        ),
        on(
            "range",
            json!({"ranges": [{"from": 1_580_725_230_123_i64}]}),
        ),
        on("histogram", json!({"interval": 1e12, "min_doc_count": 1})),
        json!({"composite": {"sources": [{"by": {"terms": {"field": "n"}}}]}}),
    ] {
        let body = json!({"size": 0, "aggs": {"a": agg}}).to_string();
        let answer = ok("POST", &format!("/{name}/_search"), Some(&body)).await;
        shown.push(json!({"agg": agg, "found": answer["aggregations"]["a"]}));
    }

    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}

#[rstest]
#[case::before_1970(json!("1969-12-31T23:59:59Z"))]
#[case::negative(json!(-1))]
#[case::after_2262(json!("2262-04-11T23:47:16.854775808Z"))]
#[case::text(json!("x"))]
#[case::empty(json!(""))]
#[case::boolean(json!(true))]
#[case::object(json!({"a": 1}))]
#[tokio::test]
async fn values_it_does_not_hold_are_refused_or_skipped(#[case] value: Value) {
    let name = unique_name("date-nanos-bad");
    let body = json!({"mappings": {"properties": {
        "n": {"type": "date_nanos"},
        "i": {"type": "date_nanos", "ignore_malformed": true},
    }}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let path = format!("/{name}/_doc/1?refresh=true");
    let (status, refused) = call("PUT", &path, Some(&json!({"n": value}).to_string())).await;
    let reason = &refused["error"]["reason"];
    call("PUT", &path, Some(&json!({"i": value}).to_string())).await;
    let found = ok("GET", &format!("/{name}/_doc/1"), None).await;

    let shown = json!({"status": status.as_u16(), "reason": reason, "ignored": found["_ignored"]});
    insta::with_settings!({snapshot_suffix => test_name(&value)}, {
        assert_json_snapshot!(shown);
    });
    delete_index_quietly(&name).await;
}

/// A name for the snapshot of `value`.
fn test_name(value: &Value) -> String {
    value
        .to_string()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect()
}

#[tokio::test]
async fn mappings_show_and_keep_the_type() {
    let name = unique_name("date-nanos-mapping");
    let body = json!({"mappings": {"properties": {
        "plain": {"type": "date_nanos"},
        "format": {"type": "date_nanos", "format": "epoch_second||strict_date_optional_time_nanos"},
        "date": {"type": "date"},
    }}});
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let mapping = ok("GET", &format!("/{name}/_mapping"), None).await;
    let mut shown = vec![mapping[name.as_str()]["mappings"].clone()];
    for (field, change) in [
        ("plain", json!({"type": "date"})),
        ("date", json!({"type": "date_nanos"})),
        ("plain", json!({"type": "date_nanos", "format": "yyyy"})),
        ("new", json!({"type": "date_nanos", "zork": 1})),
    ] {
        let body = json!({"properties": {field: change}}).to_string();
        let (status, answer) = call("PUT", &format!("/{name}/_mapping"), Some(&body)).await;
        shown.push(json!({"change": change, "status": status.as_u16(), "error": answer["error"]["reason"]}));
    }
    let caps = ok("GET", &format!("/{name}/_field_caps?fields=plain"), None).await;
    shown.push(caps["fields"].clone());

    assert_json_snapshot!(shown);
    delete_index_quietly(&name).await;
}
