//! Sorts and aggregations on the words of a `text` field with `fielddata`.

use super::{
    Map, StatusCode, TEXTS, Value, assert_json_snapshot, call, delete_index_quietly, index_of,
    json, ok, put, reasons, rstest,
};

async fn index() -> String {
    let fields = json!({
        "words": {"type": "text", "fielddata": true, "fields": {
            "plain": {"type": "text", "analyzer": "simple", "fielddata": true},
        }},
        "match_only": {"type": "match_only_text", "fielddata": true},
        "once": {"type": "text", "fielddata": true, "index_options": "docs"},
        "without": {"type": "text"},
    });
    let mut texts = TEXTS.map(Value::from).to_vec();
    texts.extend([json!(""), json!(["Straße 9", "10 quick"])]);
    let index = index_of("fielddata", fields.as_object().unwrap(), &texts).await;
    // One that has nothing, and one that is gone.
    put(&index, "none", &json!({"n": 9})).await;
    ok("DELETE", &format!("/{index}/_doc/4?refresh=true"), None).await;
    index
}

async fn answer(index: &str, body: &Value) -> Value {
    let path = format!("/{index}/_search");
    let (status, answer) = call("POST", &path, Some(&body.to_string())).await;
    if status != StatusCode::OK {
        return reasons(&answer, index);
    }
    let hits = answer["hits"]["hits"].as_array().unwrap().iter();
    let hits: Vec<Value> = hits
        .map(|hit| json!([hit["_id"], hit["sort"], hit["fields"]]))
        .collect();
    json!([answer["aggregations"]["a"], hits])
}

#[rstest]
#[case::terms("terms", |f: &str| json!({"terms": {"field": f, "size": 50}}))]
#[case::included("included", |f: &str| json!({"terms": {"field": f, "include": "d.*", "order": {"_key": "desc"}}}))]
#[case::missing_value("missing_value", |f: &str| json!({"terms": {"field": f, "missing": "none", "size": 3}}))]
#[case::cardinality("cardinality", |f: &str| json!({"cardinality": {"field": f}}))]
#[case::value_count("value_count", |f: &str| json!({"value_count": {"field": f}}))]
#[case::missing("missing", |f: &str| json!({"missing": {"field": f}}))]
#[case::composite("composite", |f: &str| json!({"composite": {"size": 4, "sources": [{"w": {"terms": {"field": f}}}]}}))]
#[case::avg("avg", |f: &str| json!({"avg": {"field": f}}))]
#[case::histogram("histogram", |f: &str| json!({"histogram": {"field": f, "interval": 1}}))]
#[case::weighted("weighted", |f: &str| json!({"weighted_avg": {"value": {"field": f}, "weight": {"field": f}}}))]
#[case::format("format", |f: &str| json!({"terms": {"field": f, "format": "0.0"}}))]
#[tokio::test]
async fn aggregated(#[case] name: &str, #[case] agg: fn(&str) -> Value) {
    let index = index().await;
    let mut seen = Map::new();
    for field in ["words", "words.plain", "match_only", "once", "without"] {
        let body = json!({"size": 0, "aggs": {"a": agg(field)}});
        seen.insert(field.to_owned(), answer(&index, &body).await);
    }
    delete_index_quietly(&index).await;
    insta::with_settings!({snapshot_suffix => name}, {
        assert_json_snapshot!("aggregated", seen);
    });
}

#[tokio::test]
async fn sorted_and_shown() {
    let index = index().await;
    let mut seen = Vec::new();
    for body in [
        json!({"sort": [{"words": "asc"}, "n"]}),
        json!({"sort": [{"words": "desc"}, "n"]}),
        json!({"sort": [{"words": {"order": "asc", "mode": "max", "missing": "_first"}}, "n"]}),
        json!({"sort": [{"words.plain": {"order": "asc", "missing": "e"}}, "n"]}),
        json!({"sort": [{"words": {"order": "asc", "mode": "avg"}}]}),
        json!({"sort": [{"words": "asc"}, "n"], "search_after": ["brown", 0]}),
        json!({"docvalue_fields": ["words", "words.plain"], "sort": ["n"]}),
        json!({"docvalue_fields": ["without"]}),
        json!({"sort": ["without"]}),
    ] {
        seen.push(json!({"body": body, "answer": answer(&index, &body).await}));
    }
    let caps = ok("GET", &format!("/{index}/_field_caps?fields=w*,once"), None).await;
    seen.push(caps["fields"].clone());
    delete_index_quietly(&index).await;
    assert_json_snapshot!(seen);
}
