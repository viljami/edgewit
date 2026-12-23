//! Searches on `keyword` fields with a `normalizer` or `split_queries_on_whitespace`, as OpenSearch 3.10.1 answers them:
//! queries, highlights, aggregations, sorting, `fields` and `collapse`.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/keyword/>

use std::fmt::Write as _;

use insta::assert_json_snapshot;
use rstest::rstest;
use serde_json::{Value, json};

use crate::transcript::Transcript;

/// The values of each field: `n` drops case and accents and spells out `&`, `up` writes capitals and skips values over 5
/// characters, `twice` doubles each `a`; `split` and `words` split the text of a query on whitespace.
fn body() -> Value {
    let words = json!({"type": "keyword", "normalizer": "n", "split_queries_on_whitespace": true});
    json!({
        "settings": {
            "number_of_shards": 1, "number_of_replicas": 0,
            "analysis": {
                "char_filter": {
                    "and": {"type": "mapping", "mappings": ["&=>and"]},
                    "twice": {"type": "mapping", "mappings": ["a=>aa"]},
                },
                "normalizer": {
                    "n": {"char_filter": ["and"], "filter": ["lowercase", "asciifolding"]},
                    "up": {"filter": ["uppercase"]},
                    "twice": {"char_filter": ["twice"]},
                },
            },
        },
        "mappings": {"properties": {
            "n": {"type": "keyword", "normalizer": "n"},
            "up": {"type": "keyword", "normalizer": "up", "ignore_above": 5},
            "twice": {"type": "keyword", "normalizer": "twice"},
            "split": {"type": "keyword", "split_queries_on_whitespace": true},
            "words": words,
            "t": {"type": "text", "fields": {"raw": {"type": "keyword", "normalizer": "n"}}},
        }},
    })
}

async fn with_documents() -> Transcript {
    let mut t = Transcript::create("normalizer-queries", &body()).await;
    let values = [
        json!("Foo"),
        json!("foo"),
        json!("FOO Bar"),
        json!("Élan"),
        json!("A&B"),
        json!(["aandb", "Zed"]),
        json!("a*b"),
        json!(true),
        json!("Banana"),
        json!(""),
    ];
    let mut bulk = String::new();
    for (id, value) in values.iter().enumerate() {
        let document = json!({
            "n": value, "up": value, "twice": value, "split": value, "words": value, "t": value,
        });
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{id}\"}}}}\n{document}").unwrap();
    }
    t.setup("POST", "/{index}/_bulk?refresh=true", &bulk).await;
    t
}

/// What `query` finds, with scores and marks, and what it is in Lucene, but for those that
/// OpenSearch shows with an address and Edgewit by their name.
async fn found(t: &mut Transcript, query: &Value) -> Value {
    let body = json!({"query": query}).to_string();
    let path = "/{index}/_validate/query?explain=true";
    let explained = t.send("POST", path, Some(&body)).await;
    let shown_as = &explained["explanations"][0]["explanation"];
    let shown = query.to_string();
    let by_name = ["case_insensitive", "multi_match", "query_string"]
        .iter()
        .any(|name| shown.contains(name));
    let highlight = json!({"fields": {"*": {}}});
    let body = json!({"query": query, "sort": ["_score", "_doc"], "highlight": highlight});
    let path = "/{index}/_search";
    let answer = t.send("POST", path, Some(&body.to_string())).await;
    let Some(hits) = answer["hits"]["hits"].as_array() else {
        return json!({"query": query, "error": answer["error"]["root_cause"][0]["reason"]});
    };
    let line = |hit: &Value| json!([hit["_id"], hit["_score"], hit["highlight"]]);
    json!({
        "query": query,
        "is": if by_name { &Value::Null } else { shown_as },
        "hits": hits.iter().map(line).collect::<Vec<_>>(),
    })
}

async fn all_found(queries: &[Value]) -> Vec<Value> {
    let mut t = with_documents().await;
    let mut answers = Vec::new();
    for query in queries {
        answers.push(found(&mut t, query).await);
    }
    t.finish().await;
    answers
}

#[rstest]
#[case::terms("terms", &[
    json!({"term": {"n": "FÓO"}}),
    json!({"term": {"n": {"value": "FOO", "case_insensitive": true}}}),
    json!({"term": {"n": true}}),
    json!({"term": {"up": "foo bar"}}),
    json!({"term": {"up": {"value": "Foo", "boost": 2}}}),
    json!({"term": {"twice": "Banana"}}),
    json!({"term": {"twice": "Baanaanaa"}}),
    json!({"term": {"words": "FOO BAR"}}),
    json!({"term": {"t.raw": "ELAN"}}),
    json!({"terms": {"n": ["Zed", "FOO", "A&B", "foo"]}}),
])]
#[case::ranges("ranges", &[
    json!({"range": {"n": {"gte": "B", "lt": "FOO"}}}),
    json!({"range": {"up": {"gt": "foo"}}}),
    json!({"range": {"n": {"lte": "É"}}}),
    json!({"range": {"n": {"gt": ""}}}),
])]
#[case::patterns("patterns", &[
    json!({"prefix": {"n": "FO"}}),
    json!({"prefix": {"n": "A&"}}),
    json!({"prefix": {"twice": "Ba"}}),
    json!({"wildcard": {"n": "É*N"}}),
    json!({"wildcard": {"n": "?OO*"}}),
    json!({"wildcard": {"n": "A&*"}}),
    json!({"wildcard": {"n": "A\\*B"}}),
    json!({"wildcard": {"up": {"value": "f\\oo", "case_insensitive": true}}}),
    json!({"wildcard": {"up": "f\\oo"}}),
    json!({"regexp": {"n": "FO+.*"}}),
    json!({"regexp": {"up": "f.o"}}),
])]
#[case::near("near", &[
    json!({"fuzzy": {"n": "FOE"}}),
    json!({"fuzzy": {"n": {"value": "", "fuzziness": 1}}}),
    json!({"fuzzy": {"n": {"value": "fo", "fuzziness": 2}}}),
    json!({"match": {"up": {"query": "fob", "fuzziness": 1}}}),
])]
#[case::matches("match", &[
    json!({"match": {"n": "FOO BAR"}}),
    json!({"match": {"split": "Foo A&B zz"}}),
    json!({"match": {"split": {"query": "Foo Zed", "operator": "and"}}}),
    json!({"match": {"split": "FOO Bar"}}),
    json!({"match": {"split": " "}}),
    json!({"match": {"split": {"query": " ", "zero_terms_query": "all"}}}),
    json!({"match": {"words": {"query": "A&B ZED", "operator": "and"}}}),
    json!({"match": {"words": {"query": "ÉLAN foo", "minimum_should_match": 1, "boost": 3}}}),
    json!({"match": {"words": {"query": "FOO Bar", "analyzer": "keyword"}}}),
    json!({"match": {"n": {"query": "Foo Zed", "analyzer": "whitespace"}}}),
    json!({"match_bool_prefix": {"words": "ZED FO"}}),
    json!({"match_phrase": {"n": "FOO BAR"}}),
    json!({"match_phrase_prefix": {"n": "FOO"}}),
])]
#[case::several_fields("several_fields", &[
    json!({"multi_match": {"query": "FOO zed", "fields": ["n", "words", "t"]}}),
    json!({"multi_match": {"query": "FOO bar", "fields": ["n", "words"], "type": "cross_fields", "operator": "and"}}),
    json!({"multi_match": {"query": "FOO bar", "fields": ["words", "n"], "type": "cross_fields"}}),
    json!({"multi_match": {"query": "zed zed", "fields": ["split", "twice"], "type": "cross_fields"}}),
    json!({"multi_match": {"query": "FOO zed", "fields": ["split", "words"], "type": "most_fields"}}),
    json!({"query_string": {"query": "n:FOO* OR words:(ZED Élan)"}}),
    json!({"query_string": {"query": "\"foo bar\"", "fields": ["n", "up"]}}),
    json!({"simple_query_string": {"query": "FOO | Zed", "fields": ["n"]}}),
])]
#[tokio::test]
async fn queries_find(#[case] name: &str, #[case] queries: &[Value]) {
    assert_json_snapshot!(name, all_found(queries).await);
}

/// Buckets, sort values and doc values are normalized; `_source` stays as it was sent, and `fields` are normalized.
#[tokio::test]
async fn values_are_shown_normalized() {
    let mut t = with_documents().await;
    let bodies = [
        json!({"size": 0, "aggs": {
            "n": {"terms": {"field": "n", "size": 20}},
            "up": {"terms": {"field": "up", "size": 20, "missing": "None", "order": {"_key": "desc"}}},
            "different": {"cardinality": {"field": "n"}},
            "pages": {"composite": {"size": 3, "after": {"k": "banana"}, "sources": [{"k": {"terms": {"field": "n"}}}]}},
        }}),
        json!({"size": 4, "sort": [{"n": "desc"}, "_doc"], "_source": ["n"], "fields": ["*"], "docvalue_fields": ["up"]}),
        json!({"size": 3, "sort": [{"up": "asc"}, "_doc"], "search_after": ["FOO", 0], "_source": false}),
        json!({"query": {"terms": {"up": ["foo", "a&b", "true"]}}, "sort": ["_doc"], "collapse": {"field": "up"}, "_source": false}),
    ];
    let mut answers = Vec::new();
    for body in bodies {
        let answer = t
            .send("POST", "/{index}/_search", Some(&body.to_string()))
            .await;
        answers.push(json!({
            "body": body, "hits": answer["hits"]["hits"], "aggregations": answer["aggregations"], "error": answer["error"]["reason"],
        }));
    }
    t.finish().await;

    assert_json_snapshot!(answers);
}

/// The values of `nested` objects are normalized too, and `inner_hits` and aggregations in them show it.
#[tokio::test]
async fn nested_values_are_normalized() {
    let mut body = body();
    body["mappings"]["properties"] = json!({
        "o": {"type": "nested", "properties": {"n": {"type": "keyword", "normalizer": "n"}}},
    });
    let mut t = Transcript::create("normalizer-nested", &body).await;
    let document = json!({"o": [{"n": "A&B"}, {"n": "Zed"}]}).to_string();
    t.setup("PUT", "/{index}/_doc/1?refresh=true", &document)
        .await;
    let body = json!({
        "query": {"nested": {
            "path": "o", "query": {"term": {"o.n": "a&B"}}, "inner_hits": {"docvalue_fields": ["o.n"], "highlight": {"fields": {"o.n": {}}}},
        }},
        "aggs": {"o": {"nested": {"path": "o"}, "aggs": {"n": {"terms": {"field": "o.n"}}}}},
    });
    let answer = t
        .send("POST", "/{index}/_search", Some(&body.to_string()))
        .await;
    t.finish().await;

    assert_json_snapshot!(json!([answer["hits"], answer["aggregations"]]));
}
