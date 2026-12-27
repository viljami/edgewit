//! `index.sort.*`: an index that keeps its documents in order, as OpenSearch 3.10.1 answers it (ADR 0273).
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/index-settings/>

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, unique_name},
    shapes::refusal,
};

fn mappings() -> Value {
    json!({"properties": {
        "n": {"type": "integer"}, "l": {"type": "long"}, "f": {"type": "float"}, "k": {"type": "keyword"},
        "d": {"type": "date"}, "dn": {"type": "date_nanos"}, "b": {"type": "boolean"}, "ip": {"type": "ip"},
        "t": {"type": "text", "fields": {"k": {"type": "keyword"}}}, "tf": {"type": "text", "fielddata": true},
        "a": {"type": "alias", "path": "n"}, "o": {"properties": {"n": {"type": "long"}}},
        "ne": {"type": "nested", "properties": {"n": {"type": "long"}}}, "g": {"type": "geo_point"},
        "nd": {"type": "long", "doc_values": false}, "hf": {"type": "half_float"}, "ul": {"type": "unsigned_long"},
        "sf": {"type": "scaled_float", "scaling_factor": 10}, "w": {"type": "wildcard"}, "r": {"type": "ip_range"},
        "c": {"type": "constant_keyword", "value": "x"}, "tc": {"type": "token_count", "analyzer": "standard"},
    }})
}

/// The body of an index of one shard with `sort`.
fn body(sort: &Value) -> String {
    let settings = json!({"number_of_shards": 1, "number_of_replicas": 0, "sort": sort});
    json!({"settings": {"index": settings}, "mappings": mappings()}).to_string()
}

/// `value` with `name` written as `INDEX`.
fn unnamed(value: &Value, name: &str) -> Value {
    serde_json::from_str(&value.to_string().replace(name, "INDEX")).unwrap()
}

/// What an index with `sort` is refused for, or the settings that it shows.
async fn made(sort: &Value) -> Value {
    let index = unique_name("index-sort");
    let path = format!("/{index}");
    let (status, answer) = call("PUT", &path, Some(&body(sort))).await;
    if status != StatusCode::OK {
        assert_eq!(status, StatusCode::BAD_REQUEST, "{sort}: {answer}");
        return unnamed(&json!(refusal(&answer)), &index);
    }
    let shown = ok("GET", &format!("{path}/_settings"), None).await;
    delete_index_quietly(&index).await;
    shown[&index]["settings"]["index"]["sort"].clone()
}

#[tokio::test]
async fn fields_that_order_an_index() {
    let mut answers = Map::new();
    for field in [
        "n", "l", "f", "k", "d", "dn", "b", "ip", "t.k", "a", "o.n", "tc", "t", "tf", "o", "ne",
        "ne.n", "g", "nd", "hf", "ul", "sf", "w", "r", "c", "zz", "_id", "_score", "_doc",
    ] {
        answers.insert(field.to_owned(), made(&json!({ "field": field })).await);
    }
    assert_json_snapshot!("index_sort_fields", answers);
}

#[tokio::test]
async fn settings_of_an_order() {
    let mut answers = Vec::new();
    for sort in [
        json!({"field": ["d", "n"], "order": ["desc", "asc"], "mode": ["max", "min"], "missing": ["_first", "_last"]}),
        json!({"field": "d,n", "order": "DESC,asc"}),
        json!({"field": ["n", "n"]}),
        json!({"field": []}),
        json!({"order": "desc"}),
        json!({"field": "n", "order": "x"}),
        json!({"field": ["n", "d"], "order": "desc"}),
        json!({"mode": "min"}),
        json!({"field": "n", "mode": "avg"}),
        json!({"field": "n", "mode": "x"}),
        json!({"field": ["n", "d"], "mode": ["max"]}),
        json!({"missing": "_last"}),
        json!({"field": "n", "missing": "5"}),
        json!({"field": ["n", "d"], "missing": ["_last"]}),
        json!({"field": "n", "zz": 1}),
    ] {
        answers.push(json!([sort, made(&sort).await]));
    }
    assert_json_snapshot!("index_sort_settings", answers);
}

/// Documents with every kind of value, some without one, and a tie in all but `l`.
fn documents() -> Vec<Value> {
    (0_u8..24)
        .map(|n| {
            let mut source = json!({
                "l": n, "n": [n % 4, 9 - n % 3], "f": f64::from(n % 5) - 1.5, "b": n % 2 == 0,
                "d": format!("20{:02}-01-01", n % 7), "ip": format!("10.0.0.{}", n % 11),
                "dn": format!("2020-01-01T00:00:00.00000000{}Z", n % 9),
            });
            if n % 5 != 0 {
                source["k"] = json!(["b", "a", "aa", "é"][usize::from(n % 4)]);
            }
            if n % 6 == 0 {
                source["n"] = Value::Null;
            }
            source
        })
        .collect()
}

/// An index with `sort` and [`documents`], in one segment.
async fn filled(sort: &Value) -> String {
    let index = unique_name("index-sort");
    ok("PUT", &format!("/{index}"), Some(&body(sort))).await;
    for (id, source) in documents().iter().enumerate() {
        let path = format!("/{index}/_doc/{id}?refresh={}", id % 9 == 8);
        let (status, answer) = call("PUT", &path, Some(&source.to_string())).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    ok(
        "POST",
        &format!("/{index}/_forcemerge?max_num_segments=1"),
        None,
    )
    .await;
    ok("POST", &format!("/{index}/_refresh"), None).await;
    index
}

fn ids(answer: &Value) -> Vec<&str> {
    let hits = answer["hits"]["hits"].as_array().unwrap();
    hits.iter()
        .map(|hit| hit["_id"].as_str().unwrap())
        .collect()
}

/// Without a sort, documents are found as the index keeps them; and with the sort of the index the first of them.
#[rstest]
#[case::whole(json!({"field": ["n", "l"]}))]
#[case::whole_descending(json!({"field": ["n", "l"], "order": ["desc", "asc"]}))]
#[case::other_values(json!({"field": ["n", "l"], "mode": ["max", "min"], "missing": ["_first", "_last"]}))]
#[case::fraction(json!({"field": ["f", "l"], "order": ["desc", "desc"]}))]
#[case::flag(json!({"field": ["b", "l"]}))]
#[case::date(json!({"field": ["d", "l"], "order": ["desc", "asc"]}))]
#[case::nanoseconds(json!({"field": ["dn", "l"]}))]
#[case::address(json!({"field": ["ip", "l"]}))]
#[case::text(json!({"field": ["k", "l"]}))]
#[case::text_descending(json!({"field": ["k", "l"], "order": ["desc", "asc"], "missing": ["_first", "_last"]}))]
#[case::one(json!({"field": "l", "order": "desc"}))]
#[tokio::test]
async fn documents_are_kept_in_order(#[case] sort: Value) {
    let index = filled(&sort).await;
    let search = format!("/{index}/_search");
    let list = |key: &str| match &sort[key] {
        Value::Array(values) => values.clone(),
        Value::Null => vec![],
        value => vec![value.clone()],
    };
    let entries: Vec<Value> = list("field")
        .iter()
        .enumerate()
        .map(|(at, field)| {
            let mut entry = Map::new();
            for key in ["order", "mode", "missing"] {
                if let Some(value) = list(key).get(at) {
                    entry.insert(key.to_owned(), value.clone());
                }
            }
            json!({ field.as_str().unwrap(): entry })
        })
        .collect();

    let all = ok("GET", &search, Some(r#"{"size": 30}"#)).await;
    let request = json!({"size": 5, "sort": entries, "track_total_hits": 7}).to_string();
    let first = ok("GET", &search, Some(&request)).await;
    let request =
        json!({"size": 5, "sort": entries, "search_after": first["hits"]["hits"][4]["sort"]});
    let next = ok("GET", &search, Some(&request.to_string())).await;
    assert_eq!(ids(&all)[..5], ids(&first)[..]);
    assert_eq!(ids(&all)[5..10], ids(&next)[..]);

    let segments = ok("GET", &format!("/{index}/_segments"), None).await;
    let segments = &segments["indices"][&index]["shards"]["0"][0]["segments"];
    let (_, segment) = segments.as_object().unwrap().iter().next().unwrap();
    delete_index_quietly(&index).await;
    let case = std::thread::current()
        .name()
        .unwrap()
        .rsplit("::")
        .next()
        .unwrap()
        .to_owned();
    let shown = json!({"ids": ids(&all), "total": first["hits"]["total"], "sort": segment["sort"]});
    assert_json_snapshot!(format!("index_sort_order@{case}"), shown);
}

/// An order is chosen once: not by an update, open or closed, nor by a copy with other shards, which keeps it.
#[tokio::test]
async fn an_order_never_changes() {
    let index = filled(&json!({"field": "l", "order": "desc"})).await;
    let mut answers = Vec::new();
    let settings = format!("/{index}/_settings");
    let update = r#"{"index.sort.field": "n"}"#;
    let (status, kind, reason) = refused("PUT", &settings, Some(update)).await;
    let reason = reason.split(" for open indices").next().unwrap().to_owned();
    answers.push(json!([status, kind, reason]));
    ok("PUT", &settings, Some(r#"{"index.blocks.write": true}"#)).await;
    let other = format!("/{index}/_split/{index}-2");
    let sort =
        json!({"settings": {"index.number_of_shards": 2, "index.sort.field": "n"}}).to_string();
    answers.push(json!(refused("PUT", &other, Some(&sort)).await));
    ok("PUT", &format!("/{index}/_clone/{index}-2"), None).await;
    let copy = ok("GET", &format!("/{index}-2/_settings"), None).await;
    answers.push(copy[format!("{index}-2")]["settings"]["index"]["sort"].clone());
    let health = format!(
        "/_cluster/health/{index}-2?wait_for_status=yellow&wait_for_no_initializing_shards=true"
    );
    ok("GET", &health, None).await;
    let found = ok("GET", &format!("/{index}-2/_search?size=3"), None).await;
    answers.push(json!(ids(&found)));

    ok("POST", &format!("/{index}/_close"), None).await;
    answers.push(json!(refused("PUT", &settings, Some(update)).await));
    delete_index_quietly(&format!("{index}-2")).await;
    delete_index_quietly(&index).await;
    assert_json_snapshot!("index_sort_changes", unnamed(&json!(answers), &index));
}

/// A template's order is checked on its own, and against the fields once there is an index.
#[tokio::test]
async fn an_order_from_a_template() {
    let name = unique_name("index-sort");
    let path = format!("/_index_template/{name}");
    let template = |sort: Value| {
        let template = json!({"settings": {"index": {"sort": sort}}, "mappings": mappings()});
        json!({"index_patterns": [format!("{name}*")], "priority": 7000, "template": template})
            .to_string()
    };
    let mut answers = Vec::new();
    let sizes = template(json!({"field": "n", "order": ["asc", "desc"]}));
    let (_, answer) = call("PUT", &path, Some(&sizes)).await;
    answers.push(json!(refusal(&answer)));
    ok("PUT", &path, Some(&template(json!({"field": "zz"})))).await;
    let (_, answer) = call("PUT", &format!("/{name}-1"), None).await;
    answers.push(json!(refusal(&answer)));
    ok("PUT", &path, Some(&template(json!({"field": "n"})))).await;
    ok("PUT", &format!("/{name}-1"), None).await;
    let shown = ok(
        "GET",
        &format!("/{name}-1/_settings?include_defaults=true&flat_settings=true"),
        None,
    )
    .await;
    let shown = &shown[format!("{name}-1")];
    for key in ["field", "order", "mode", "missing"] {
        let key = format!("index.sort.{key}");
        answers.push(json!([
            key,
            shown["settings"][&key],
            shown["defaults"][&key]
        ]));
    }
    delete_index_quietly(&format!("{name}-1")).await;
    ok("DELETE", &path, None).await;
    assert_json_snapshot!("index_sort_template", unnamed(&json!(answers), &name));
}
