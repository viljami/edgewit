//! `fields` on every field type: a value indexed once more as other types, as OpenSearch 3.10.1 answers (ADR 0204).
//! <https://docs.opensearch.org/3.10/mappings/mapping-parameters/fields/>

use insta::assert_json_snapshot;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{field_parameters_documents::written, transcript::Transcript};

/// What the field has of each value, and what the fields that read it once more have.
#[rstest]
#[case::long("long", json!([7, "8", 1.5, [1, null, 2], null, "", true, "x"]))]
#[case::double("double", json!([1.5, "2", null, "x"]))]
#[case::scaled_float("scaled_float", json!([1.26, "1.26"]))]
#[case::unsigned_long("unsigned_long", json!([7, "8"]))]
#[case::date("date", json!(["2020-01-01", 1_577_836_800_000_u64, null, "x"]))]
#[case::date_nanos("date_nanos", json!(["2020-01-01", 5]))]
#[case::boolean("boolean", json!([true, "false", null, "", "x"]))]
#[case::ip("ip", json!(["10.0.0.1", null, "x"]))]
#[case::keyword("keyword", json!(["Fox 1", 7, 1.5, true, null, ["a", null, "b"], "5", ""]))]
#[case::wildcard("wildcard", json!(["Fox", null]))]
#[case::binary("binary", json!(["eA=="]))]
#[case::geo_point("geo_point", json!(["1,2", [1, 2], {"lat": 1, "lon": 2}, [[1, 2], [3, 4]], null]))]
#[case::geo_shape("geo_shape", json!(["POINT(1 2)", {"type": "Point", "coordinates": [1, 2]}]))]
#[case::completion("completion", json!(["abc", ["a", "b"], {"input": ["x", "y"], "weight": 2}]))]
#[tokio::test]
async fn values_of(#[case] kind: &str, #[case] given: Value) {
    let mut field = json!({"type": kind, "fields": {
        "word": {"type": "keyword"},
        "null": {"type": "keyword", "null_value": "NULL"},
        "text": {"type": "text", "fields": {"raw": {"type": "keyword"}}},
        "deep": {"type": "wildcard", "fields": {"er": {"type": "keyword"}}},
    }});
    if kind == "scaled_float" {
        field["scaling_factor"] = 10.into();
    }
    let documents: Vec<Value> = given
        .as_array()
        .unwrap()
        .iter()
        .map(|value| json!({"f": value}))
        .collect();
    let columns = ["f.word", "f.null", "f.text.raw", "f.deep", "f.deep.er"];
    let shown = written(json!({"properties": {"f": field}}), &documents, &columns).await;
    insta::with_settings!({snapshot_suffix => kind}, { assert_json_snapshot!(shown) });
}

/// A value must fit the fields that read it once more too, unless they skip it.
#[tokio::test]
async fn values_that_do_not_fit() {
    let properties = json!({
        "strict": {"type": "keyword", "fields": {"number": {"type": "long"}}},
        "lenient": {"type": "keyword", "fields": {"number": {"type": "long", "ignore_malformed": true}}},
        "skipped": {"type": "long", "ignore_malformed": true, "fields": {"word": {"type": "keyword"}}},
        "short": {"type": "keyword", "ignore_above": 2, "fields": {"long": {"type": "keyword"}}},
    });
    let documents = [
        json!({"strict": "7"}),
        json!({"strict": "x"}),
        json!({"strict": ["7", "x"]}),
        json!({"lenient": ["7", "x"]}),
        json!({"skipped": ["7", "x"]}),
        json!({"short": ["abc", "ab"]}),
        json!({"strict": {"a": 1}}),
    ];
    let columns = [
        "strict.number",
        "lenient.number",
        "skipped",
        "skipped.word",
        "short",
        "short.long",
    ];
    assert_json_snapshot!(written(json!({ "properties": properties }), &documents, &columns).await);
}

/// Every mapping that is refused, and how those that are taken are shown.
#[tokio::test]
async fn mappings() {
    let word = json!({"type": "keyword"});
    let mut t = Transcript::create("multi-fields-mappings", &json!({})).await;
    for (name, field) in [
        (
            "flat",
            json!({"type": "flat_object", "fields": {"k": word}}),
        ),
        (
            "in_object",
            json!({"type": "long", "fields": {"k": {"type": "object"}}}),
        ),
        (
            "in_nested",
            json!({"type": "long", "fields": {"k": {"type": "nested"}}}),
        ),
        (
            "in_alias",
            json!({"type": "long", "fields": {"k": {"type": "alias", "path": "x"}}}),
        ),
        ("text", json!({"type": "long", "fields": "k"})),
        ("list", json!({"type": "long", "fields": ["k"]})),
        ("no_type", json!({"type": "long", "fields": {"k": {}}})),
        (
            "unknown",
            json!({"type": "date", "fields": {"k": {"type": "keyword", "nope": 1}}}),
        ),
        ("nothing", json!({"type": "ip", "fields": {}})),
        ("empty", json!({"type": "ip", "fields": []})),
        (
            "copy",
            json!({"type": "long", "fields": {"k": {"type": "keyword", "copy_to": "x"}}}),
        ),
        (
            "deep",
            json!({"type": "ip", "fields": {"a": {"type": "long", "fields": {"b": word}}}}),
        ),
        (
            "point",
            json!({"type": "geo_point", "ignore_malformed": true, "fields": {"hash": word}}),
        ),
        (
            "shape",
            json!({"type": "geo_shape", "orientation": "left", "fields": {"k": word}}),
        ),
        (
            "suggest",
            json!({"type": "completion", "fields": {"k": word, "again": {"type": "completion"}}}),
        ),
    ] {
        let body = json!({"properties": {name: field}}).to_string();
        t.send("PUT", "/{index}/_mapping", Some(&body)).await;
    }
    t.send("GET", "/{index}/_mapping", None).await;
    t.send(
        "GET",
        "/{index}/_field_caps?fields=*p,deep.*,point.*,s*",
        None,
    )
    .await;
    assert_json_snapshot!(t.finish().await);
}

/// An update adds fields to those there are, and leaves out none.
#[tokio::test]
async fn updates() {
    let body = json!({"mappings": {"properties": {
        "n": {"type": "long", "fields": {"word": {"type": "keyword"}}},
        "plain": {"type": "date"},
    }}});
    let mut t = Transcript::create("multi-fields-updates", &body).await;
    t.setup(
        "PUT",
        "/{index}/_doc/1?refresh=true",
        r#"{"n": 1, "plain": "2020-01-01"}"#,
    )
    .await;
    for update in [
        json!({"n": {"type": "long", "fields": {"text": {"type": "text"}}}}),
        json!({"n": {"type": "long"}}),
        json!({"n": {"type": "long", "fields": {"word": {"type": "keyword", "ignore_above": 5}}}}),
        json!({"n": {"type": "long", "fields": {"word": {"type": "long"}}}}),
        json!({"n": {"type": "integer", "fields": {"word": {"type": "keyword"}}}}),
        json!({"plain": {"type": "date", "fields": {"word": {"type": "keyword"}}}}),
        json!({"plain": {"type": "keyword", "fields": {"word": {"type": "keyword"}}}}),
    ] {
        let body = json!({ "properties": update }).to_string();
        t.send("PUT", "/{index}/_mapping", Some(&body)).await;
        t.send("GET", "/{index}/_mapping", None).await;
    }
    t.setup(
        "PUT",
        "/{index}/_doc/2?refresh=true",
        r#"{"n": 2, "plain": "2021-01-01"}"#,
    )
    .await;
    let search = json!({"query": {"exists": {"field": "plain.word"}}, "docvalue_fields": ["n.word", "plain.word"]}).to_string();
    t.send(
        "POST",
        "/{index}/_search?filter_path=hits.hits",
        Some(&search),
    )
    .await;
    assert_json_snapshot!(t.finish().await);
}

/// Searches of the fields that read a value once more.
#[tokio::test]
async fn searches() {
    let body = json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": {
        "code": {"type": "long", "fields": {"word": {"type": "keyword"}, "text": {"type": "text"}}},
        "title": {"type": "keyword", "fields": {"text": {"type": "text", "analyzer": "english"}}},
        "at": {"type": "geo_point", "fields": {"hash": {"type": "keyword"}}},
        "n": {"type": "nested", "properties": {
            "id": {"type": "ip", "fields": {"word": {"type": "keyword"}}},
        }},
    }}});
    let mut t = Transcript::create("multi-fields-searches", &body).await;
    for (id, document) in [
        json!({"code": 100, "title": "Running foxes", "at": "1,2", "n": [{"id": "10.0.0.1"}]}),
        json!({"code": 1000, "title": "A dog runs", "at": "1,2.1", "n": [{"id": "10.0.0.2"}]}),
        json!({"code": [20, 100], "title": "Birds"}),
    ]
    .iter()
    .enumerate()
    {
        let path = format!("/{{index}}/_doc/{id}?refresh=true");
        t.setup("PUT", &path, &document.to_string()).await;
    }
    for search in [
        json!({"query": {"prefix": {"code.word": "10"}}, "sort": "code.word"}),
        json!({"query": {"match": {"title.text": "run"}}, "highlight": {"fields": {"title.text": {}}}}),
        json!({"query": {"term": {"title": "Birds"}}, "fields": ["title*", "code.word"]}),
        json!({"query": {"multi_match": {"query": "fox", "fields": ["title", "title.*"]}}}),
        json!({"query": {"prefix": {"at.hash": "s01m"}}}),
        json!({"query": {"exists": {"field": "at.hash"}}}),
        json!({"query": {"match": {"code.text": "20"}}}),
        json!({"query": {"query_string": {"query": "code.word:100*"}}, "sort": [{"code": "desc"}]}),
        json!({"query": {"nested": {"path": "n", "query": {"wildcard": {"n.id.word": "*.2"}}}}}),
        json!({"size": 0, "aggs": {"codes": {"terms": {"field": "code.word"}}, "sum": {"sum": {"field": "code"}}}}),
    ] {
        let path = "/{index}/_search?filter_path=-took,-terminated_early";
        t.send("POST", path, Some(&search.to_string())).await;
    }
    assert_json_snapshot!(t.finish().await);
}

/// New fields that a dynamic template maps with `fields`.
#[tokio::test]
async fn dynamic_templates() {
    let mappings = json!({"dynamic_templates": [{"numbers": {
        "match_mapping_type": "long",
        "mapping": {"type": "{dynamic_type}", "fields": {"word": {"type": "keyword"}}},
    }}]});
    let documents = [json!({"a": 1, "b": {"c": 2}}), json!({"a": "3"})];
    assert_json_snapshot!(written(mappings, &documents, &["a.word", "b.c.word"]).await);
}
