//! `ignore_above`: a `keyword` value longer than it is kept in `_source` and found nowhere else.
//! <https://docs.opensearch.org/3.10/mappings/mapping-parameters/ignore-above/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// The documents, by id, with the ones whose value fits `ignore_above: 5` first: length is counted as Java counts it,
/// where an emoji is two characters.
const FIT: [(&str, &str); 3] = [("five", "abcde"), ("umlauts", "äöäöä"), ("emoji", "😀😀")];
const TOO_LONG: [(&str, &str); 3] = [
    ("six", "abcdef"),
    ("long_umlauts", "äöäöäö"),
    ("long_emoji", "😀😀😀"),
];

/// An index with [`FIT`], [`TOO_LONG`], an array with one value too long (`mixed`) and a number too long (`number`),
/// each in a `keyword` field `k` and a `text` field `t` with a `keyword` subfield.
async fn index() -> String {
    let name = unique_name("ignore-above");
    let short = json!({"type": "keyword", "ignore_above": 5});
    let mappings = json!({"mappings": {"properties": {
        "k": short, "t": {"type": "text", "fields": {"raw": short}},
    }}});
    put_index(&name, Some(&mappings)).await;
    let mut documents: Vec<(&str, Value)> = FIT
        .iter()
        .chain(&TOO_LONG)
        .map(|(id, value)| (*id, json!(value)))
        .collect();
    documents.push(("mixed", json!(["abc", "abcdef", "b"])));
    documents.push(("number", json!(123_456)));
    for (id, value) in documents {
        let body = json!({"k": value, "t": value}).to_string();
        let path = format!("/{name}/_doc/{id}?refresh=true");
        assert_eq!(call("PUT", &path, Some(&body)).await.0, 201);
    }
    name
}

async fn search(index: &str, body: &Value) -> Value {
    let path = format!("/{index}/_search");
    ok("POST", &path, Some(&body.to_string())).await
}

/// The ids `query` finds, sorted.
async fn found(index: &str, query: &Value) -> Vec<String> {
    let answer = search(index, &json!({"query": query, "size": 50})).await;
    let hits = answer["hits"]["hits"].as_array().unwrap();
    let mut ids: Vec<String> = hits
        .iter()
        .map(|hit| hit["_id"].as_str().unwrap().to_owned())
        .collect();
    ids.sort_unstable();
    ids
}

#[rstest]
#[tokio::test]
async fn a_value_is_found_only_when_it_fits(#[values("k", "t.raw")] field: &str) {
    let name = index().await;

    let mut by_term = Vec::new();
    for (id, value) in FIT.iter().chain(&TOO_LONG) {
        by_term.push((*id, found(&name, &json!({"term": {field: value}})).await));
    }
    let exists = found(&name, &json!({"exists": {"field": field}})).await;
    let prefix = found(&name, &json!({"prefix": {field: "abc"}})).await;
    let suffix = found(&name, &json!({"wildcard": {field: "*f"}})).await;
    let any = found(&name, &json!({"wildcard": {field: "*"}})).await;
    let regexp = found(&name, &json!({"regexp": {field: ".*"}})).await;
    let range = found(&name, &json!({"range": {field: {"gte": "a"}}})).await;
    let string = format!("{field}:abcdef");
    let string = found(&name, &json!({"query_string": {"query": string}})).await;
    let short = found(&name, &json!({"terms": {field: ["b", "abcdef"]}})).await;

    delete_index_quietly(&name).await;
    for (id, ids) in &by_term[..3] {
        assert_eq!(ids, &[*id]);
    }
    for (id, ids) in &by_term[3..] {
        assert_eq!(ids, &[""; 0], "{id}");
    }
    let fitting = ["emoji", "five", "mixed", "umlauts"];
    assert_eq!(exists, fitting);
    assert_eq!(any, fitting);
    assert_eq!(regexp, fitting);
    assert_eq!(range, fitting);
    assert_eq!(prefix, ["five", "mixed"]);
    assert_eq!(suffix, [""; 0]);
    assert_eq!(string, [""; 0]);
    assert_eq!(short, ["mixed"]);
}

#[rstest]
#[tokio::test]
async fn a_value_too_long_has_no_doc_value(#[values("k", "t.raw")] field: &str) {
    let name = index().await;

    let aggs = json!({"size": 0, "aggs": {
        "terms": {"terms": {"field": field, "size": 50}},
        "missing": {"terms": {"field": field, "size": 1, "missing": "none"}},
        "distinct": {"cardinality": {"field": field}},
        "values": {"value_count": {"field": field}},
    }});
    let aggs = search(&name, &aggs).await["aggregations"].clone();
    let sorted = search(&name, &json!({"size": 50, "sort": [{field: "asc"}]})).await;
    let shown = json!({"size": 50, "fields": [field], "docvalue_fields": [field]});
    let shown = search(&name, &shown).await;
    let only_doc_values = json!({"size": 50, "docvalue_fields": [field]});
    let only_doc_values = search(&name, &only_doc_values).await;

    delete_index_quietly(&name).await;
    let keys: Vec<&str> = aggs["terms"]["buckets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|bucket| bucket["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, ["abc", "abcde", "b", "äöäöä", "😀😀"]);
    assert_eq!(
        aggs["missing"]["buckets"],
        json!([{"key": "none", "doc_count": 4}])
    );
    assert_eq!(aggs["distinct"]["value"], 5);
    assert_eq!(aggs["values"]["value"], 5);
    let order: Vec<&Value> = sorted["hits"]["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hit| &hit["sort"][0])
        .collect();
    assert_eq!(
        json!(order),
        json!(["abc", "abcde", "äöäöä", "😀😀", null, null, null, null])
    );
    for answer in [shown, only_doc_values] {
        for hit in answer["hits"]["hits"].as_array().unwrap() {
            let expected = match hit["_id"].as_str().unwrap() {
                "five" => json!({ field: ["abcde"] }),
                "umlauts" => json!({ field: ["äöäöä"] }),
                "emoji" => json!({ field: ["😀😀"] }),
                "mixed" => json!({ field: ["abc", "b"] }),
                _ => Value::Null,
            };
            assert_eq!(hit["fields"], expected, "{hit}");
        }
    }
}

#[tokio::test]
async fn source_and_the_text_field_keep_every_value() {
    let name = index().await;

    let long = ok("GET", &format!("/{name}/_doc/six"), None).await;
    let mixed = ok("GET", &format!("/{name}/_doc/mixed"), None).await;
    let text = found(&name, &json!({"match": {"t": "abcdef"}})).await;

    delete_index_quietly(&name).await;
    assert_eq!(long["_source"], json!({"k": "abcdef", "t": "abcdef"}));
    let values = json!(["abc", "abcdef", "b"]);
    assert_eq!(mixed["_source"], json!({"k": values, "t": values}));
    assert_eq!(text, ["mixed", "six"]);
}

#[tokio::test]
async fn a_new_limit_holds_for_documents_written_after_it() {
    let name = unique_name("ignore-above");
    let mapping = |limit: Value| {
        let mut field = json!({"type": "keyword"});
        if !limit.is_null() {
            field["ignore_above"] = limit;
        }
        json!({ "properties": { "k": field } })
    };
    let limited = json!({ "mappings": mapping(json!(3)) });
    put_index(&name, Some(&limited)).await;
    let path = format!("/{name}/_mapping");
    let write = async |id: &str| {
        let path = format!("/{name}/_doc/{id}?refresh=true");
        call("PUT", &path, Some(r#"{"k": "abcd"}"#)).await;
    };

    write("limit_of_three").await;
    ok("PUT", &path, Some(&mapping(json!(4)).to_string())).await;
    write("limit_of_four").await;
    ok("PUT", &path, Some(&mapping(json!(2)).to_string())).await;
    write("limit_of_two").await;
    ok("PUT", &path, Some(&mapping(Value::Null).to_string())).await;
    write("no_limit").await;
    let ids = found(&name, &json!({"term": {"k": "abcd"}})).await;
    let shown = ok("GET", &path, None).await;

    delete_index_quietly(&name).await;
    assert_eq!(ids, ["limit_of_four", "no_limit"]);
    assert_eq!(shown[&name]["mappings"], mapping(Value::Null));
}

#[tokio::test]
async fn a_string_mapped_dynamically_keeps_256_characters_as_a_keyword() {
    let name = unique_name("ignore-above");
    put_index(&name, None).await;
    for length in [256, 257] {
        let path = format!("/{name}/_doc/{length}?refresh=true");
        let body = json!({"s": "x".repeat(length)}).to_string();
        call("PUT", &path, Some(&body)).await;
    }

    let keyword = found(&name, &json!({"exists": {"field": "s.keyword"}})).await;
    let text = found(&name, &json!({"exists": {"field": "s"}})).await;

    delete_index_quietly(&name).await;
    assert_eq!(keyword, ["256"]);
    assert_eq!(text, ["256", "257"]);
}

#[rstest]
#[case::text(json!({"type": "text"}))]
#[case::number(json!({"type": "long"}))]
#[case::scaled(json!({"type": "scaled_float", "scaling_factor": 10}))]
#[case::date(json!({"type": "date_nanos"}))]
#[case::ip(json!({"type": "ip"}))]
#[case::flag(json!({"type": "boolean"}))]
#[tokio::test]
async fn only_a_keyword_has_it(#[case] mut field: Value) {
    let kind = field["type"].as_str().unwrap().to_owned();
    field["ignore_above"] = json!(5);
    let body = json!({"mappings": {"properties": {"x": field}}}).to_string();
    let path = format!("/{}", unique_name("ignore-above-of"));
    let answer = refused("PUT", &path, Some(&body)).await;
    let reason = format!(
        "Failed to parse mapping [_doc]: unknown parameter [ignore_above] on mapper [x] of type [{kind}]"
    );
    assert_eq!(answer, (400, "mapper_parsing_exception".to_owned(), reason));
}

#[rstest]
#[tokio::test]
async fn a_place_has_it_not(#[values("geo_point", "geo_shape")] kind: &str) {
    let field = json!({"type": kind, "ignore_above": 5});
    let body = json!({"mappings": {"properties": {"x": field}}}).to_string();
    let path = format!("/{}", unique_name("ignore-above-of"));
    let answer = refused("PUT", &path, Some(&body)).await;
    let reason = "Failed to parse mapping [_doc]: Mapping definition for [x] has unsupported parameters:  \
                  [ignore_above : 5]";
    let kind = "mapper_parsing_exception".to_owned();
    assert_eq!(answer, (400, kind, reason.to_owned()));
}
