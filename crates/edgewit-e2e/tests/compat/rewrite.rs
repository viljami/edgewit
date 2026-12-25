//! The `rewrite` methods as OpenSearch 3.10.1 has them (ADR 0252).
//! <https://docs.opensearch.org/3.10/query-dsl/rewrite-parameter/>

use std::fmt::Write;

use insta::assert_json_snapshot;
use serde_json::{Map, Value, json};

use crate::{
    call::ok,
    index::{delete_index_quietly, put_index, unique_name},
    intervals::found,
};

const METHODS: [&str; 9] = [
    "constant_score",
    "constant_score_boolean",
    "constant_score_blended",
    "scoring_boolean",
    "top_terms_1",
    "top_terms_2",
    "top_terms_boost_2",
    "top_terms_blended_freqs_2",
    "top_terms_100",
];

/// Six texts in one shard, each in fields of several types.
async fn documents() -> String {
    let name = unique_name("rewrite");
    let mappings = json!({"properties": {
        "t": {"type": "text"}, "k": {"type": "keyword"}, "unindexed": {"type": "keyword", "index": false},
        "no_values": {"type": "keyword", "doc_values": false}, "w": {"type": "wildcard"},
        "m": {"type": "match_only_text"}, "no_norms": {"type": "text", "norms": false},
        "starts": {"type": "text", "index_prefixes": {}}, "typed": {"type": "search_as_you_type"},
        "c": {"type": "constant_keyword", "value": "dog"}, "flat": {"type": "flat_object"},
        "al": {"type": "alias", "path": "t"}, "n": {"type": "integer"},
    }});
    let index = json!({"settings": {"number_of_shards": 1}, "mappings": mappings});
    put_index(&name, Some(&index)).await;
    let texts = [
        "dog dogs",
        "do",
        "cat dot cat",
        "dog dogma do dig",
        "door dog dog",
        "cot",
    ];
    let mut lines = String::new();
    for (id, text) in texts.iter().enumerate() {
        let first = text.split(' ').next();
        let line = json!({"index": {"_id": id.to_string()}});
        let document = json!({
            "t": text, "k": text.split(' ').collect::<Vec<_>>(), "unindexed": first, "no_values": first, "w": first,
            "m": text, "no_norms": text, "starts": text, "typed": text, "flat": {"a": first}, "n": id,
        });
        writeln!(lines, "{line}\n{document}").unwrap();
    }
    ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&lines)).await;
    name
}

/// What each of `queries` finds.
async fn compared(queries: impl IntoIterator<Item = Value>) -> Map<String, Value> {
    let name = documents().await;
    let mut all = Map::new();
    for query in queries {
        let answer = found(&name, &query).await;
        all.insert(query.to_string().replace('"', ""), answer);
    }
    delete_index_quietly(&name).await;
    all
}

fn asked(kind: &str, field: &str, value: &str, method: &str) -> Value {
    json!({kind: {field: {"value": value, "rewrite": method, "boost": 2}}})
}

#[tokio::test]
async fn methods() {
    let queries = METHODS.iter().flat_map(|method| {
        ["t", "k"].into_iter().flat_map(move |field| {
            [
                asked("prefix", field, "do", method),
                asked("wildcard", field, "d*g*", method),
                asked("regexp", field, "do.", method),
                asked("fuzzy", field, "dog", method),
            ]
        })
    });
    assert_json_snapshot!(compared(queries).await);
}

#[tokio::test]
async fn fields() {
    let fields = [
        "unindexed",
        "no_values",
        "w",
        "m",
        "no_norms",
        "starts",
        "typed",
        "c",
        "flat",
        "flat.a",
        "al",
        "n",
        "none",
        "_index",
        "_id",
    ];
    let methods = [
        "constant_score_blended",
        "scoring_boolean",
        "top_terms_boost_1",
    ];
    let queries = fields.into_iter().flat_map(|field| {
        let queries = methods.map(|method| asked("prefix", field, "do", method));
        queries.into_iter()
    });
    let starts = ["d", "DO", "dogma"].map(|start| {
        json!({"prefix": {"starts": {"value": start, "rewrite": "scoring_boolean", "case_insensitive": start == "DO"}}})
    });
    let longer = asked("wildcard", "starts", "do*", "scoring_boolean");
    assert_json_snapshot!(compared(queries.chain(starts).chain([longer])).await);
}

/// Every query that takes a method, inside others too.
fn queries(method: &str) -> Vec<Value> {
    let prefix = json!({"prefix": {"t": {"value": "do", "rewrite": method}}});
    let fuzzy = json!({"fuzzy": {"t": {"value": "dog", "rewrite": method}}});
    let string = |text: &str, param: &str| json!({"query_string": {"query": text, "fields": ["t", "k^3"], param: method}});
    vec![
        json!({"match": {"t": {"query": "dog cat", "fuzziness": 1, "fuzzy_rewrite": method}}}),
        json!({"match": {"t": {"query": "dog cat", "fuzzy_rewrite": method}}}),
        json!({"match": {"none": {"query": "dog cat", "fuzzy_rewrite": method}}}),
        json!({"match_bool_prefix": {"t": {"query": "dog do", "fuzziness": 1, "fuzzy_rewrite": method}}}),
        json!({"multi_match": {"query": "dog", "fields": ["t", "k"], "fuzziness": 1, "fuzzy_rewrite": method}}),
        string("do*", "rewrite"),
        string("d?g", "rewrite"),
        string("/do./", "rewrite"),
        string("dog", "rewrite"),
        string("dog~1", "rewrite"),
        string("dog~1", "fuzzy_rewrite"),
        string("do*", "fuzzy_rewrite"),
        json!({"query_string": {"query": "do*", "fields": ["starts"], "rewrite": method}}),
        json!({"span_multi": {"match": prefix}}),
        json!({"span_multi": {"match": fuzzy}}),
        json!({"bool": {"filter": [prefix]}}),
        json!({"bool": {"must_not": [prefix]}}),
        json!({"constant_score": {"filter": prefix}}),
        prefix,
        fuzzy,
        json!({"fuzzy": {"none": {"value": "dog", "rewrite": method}}}),
        json!({"prefix": {"none": {"value": "dog", "rewrite": method}}}),
        json!({"prefix": {"n": {"value": "dog", "rewrite": method}}}),
    ]
}

#[tokio::test]
async fn in_other_queries() {
    let methods = [
        "constant_score",
        "scoring_boolean",
        "top_terms_2",
        "top_terms_boost_2",
        "top_terms_blended_freqs_1",
    ];
    assert_json_snapshot!(compared(methods.into_iter().flat_map(queries)).await);
}

#[tokio::test]
async fn refused() {
    let names = [
        json!(""),
        json!("SCORING_BOOLEAN"),
        json!(" scoring_boolean"),
        json!("top_terms_"),
        json!("top_terms_x"),
        json!("top_terms_-1"),
        json!("top_terms_1.5"),
        json!("top_terms_99999999999"),
        json!("x1y"),
        json!(1),
        json!(true),
        json!(null),
    ];
    let queries_of_names = names.into_iter().flat_map(|name| {
        [
            json!({"prefix": {"t": {"value": "do", "rewrite": name}}}),
            json!({"fuzzy": {"t": {"value": "do", "rewrite": name}}}),
            json!({"match": {"t": {"query": "do", "fuzzy_rewrite": name}}}),
            json!({"query_string": {"query": "do", "fields": ["t"], "rewrite": name}}),
        ]
    });
    assert_json_snapshot!(compared(queries("x").into_iter().chain(queries_of_names)).await);
}

#[tokio::test]
async fn too_many_terms() {
    let name = unique_name("rewrite-terms");
    let mapping = json!({"settings": {"number_of_shards": 1}, "mappings": {"properties": {"t": {"type": "text"}}}});
    put_index(&name, Some(&mapping)).await;
    let words: Vec<String> = (0..1025).map(|n| format!("do{n:04}")).collect();
    let document = json!({"t": words.join(" ")}).to_string();
    let path = format!("/{name}/_doc/0?refresh=true");
    crate::call::call("PUT", &path, Some(&document)).await;

    let mut all = Map::new();
    for method in METHODS.into_iter().chain(["top_terms_boost_5000"]) {
        let prefix = |start| json!({"prefix": {"t": {"value": start, "rewrite": method}}});
        let several = json!({"bool": {"should": [prefix("do0"), prefix("do10")]}});
        for query in [prefix("do"), several] {
            let answer = found(&name, &query).await;
            all.insert(query.to_string().replace('"', ""), answer);
        }
    }
    delete_index_quietly(&name).await;
    assert_json_snapshot!(all);
}
