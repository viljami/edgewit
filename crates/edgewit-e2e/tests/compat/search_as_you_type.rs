//! `search_as_you_type` as OpenSearch 3.10.1 answers it (ADR 0230).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/search-as-you-type/>

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

const TYPE: &str = "search_as_you_type";
/// The fields that one query searches while somebody types.
const TYPED: [&str; 3] = ["f", "f._2gram", "f._3gram"];
const PARTS: [&str; 4] = ["f", "f._2gram", "f._3gram", "f._index_prefix"];

fn refusal(answer: &Value) -> Value {
    let error = &answer["error"];
    json!([
        error["type"],
        error["reason"],
        error["root_cause"][0]["type"],
        error["root_cause"][0]["reason"]
    ])
}

/// An index with such fields in each place that one can be in, and what each document was answered with.
async fn index() -> String {
    let name = unique_name("as-you-type");
    let typed = json!({ "type": TYPE });
    let body = json!({
        "settings": {
            "number_of_shards": 1,
            "analysis": {
                "filter": {"same": {"type": "synonym", "synonyms": ["ny, new york", "car, auto"]}},
                "analyzer": {
                    "gaps": {"type": "standard", "stopwords": ["the", "of"]},
                    "same": {"type": "custom", "tokenizer": "standard", "filter": ["lowercase", "same"]},
                },
            },
        },
        "mappings": {"properties": {
            "f": typed,
            "gaps": {"type": TYPE, "max_shingle_size": 2, "analyzer": "gaps"},
            "docs": {"type": TYPE, "max_shingle_size": 4, "norms": false, "index_options": "docs"},
            "k": {"type": "keyword", "fields": {"s": typed}},
            "o": {"properties": {"f": typed}},
            "x": {"type": "nested", "properties": {"f": typed}},
            "off": {"type": TYPE, "index": false, "store": true},
            "alias": {"type": "alias", "path": "f"},
            "same": {"type": TYPE, "analyzer": "same"},
            "sought": {"type": TYPE, "search_analyzer": "same"},
            "c": {"type": "keyword", "copy_to": "copied"},
            "copied": typed,
        }},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let long = "The quick brown fox jumps over the lazy dog";
    let documents = [
        json!({"f": long, "gaps": long, "docs": long, "same": "a car in new york today", "sought": "a car in new york"}),
        json!({"f": "quick brown fox", "gaps": "the end of the story", "docs": "quick brown fox", "o": {"f": "alpha beta"},
               "x": [{"f": "one two three"}, {"f": "three four"}]}),
        json!({"f": ["quick brown", "fox jumps high"], "docs": ["quick brown", "fox jumps high"], "k": "brown foxes run"}),
        json!({"f": "brown", "gaps": "brown of", "docs": "brown", "c": "alpha beta gamma", "k": "brown"}),
        json!({"f": "Quicksilver brownies foxtrot", "gaps": "quick the brown"}),
        json!({"f": 7, "k": "7"}),
        json!({"f": null}),
        json!({"f": "internationalization-of-incomprehensibilities antidisestablishmentarianism x"}),
        json!({"f": true, "docs": 1.5}),
    ];
    for (id, document) in documents.iter().enumerate() {
        let path = format!("/{name}/_doc/{id}?refresh=true");
        let (status, answer) = call("PUT", &path, Some(&document.to_string())).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    name
}

/// The hits of each body, those with equal scores by id, or why it is refused.
async fn answers(name: &str, bodies: Vec<Value>) -> Vec<Value> {
    let mut out = Vec::new();
    for body in bodies {
        let path = format!("/{name}/_search?_source=false&size=20");
        let (status, answer) = call("POST", &path, Some(&body.to_string())).await;
        let said = if status == StatusCode::OK {
            hits(&answer)
        } else {
            let error = &answer["error"];
            json!([error["type"], error["failed_shards"][0]["reason"]["reason"]])
        };
        out.push(json!([body, said]));
    }
    out
}

fn hits(answer: &Value) -> Value {
    let mut hits = answer["hits"]["hits"].as_array().unwrap().clone();
    let score = |hit: &Value| hit["_score"].as_f64().unwrap_or_default();
    hits.sort_by(|a, b| {
        let by_id = || a["_id"].as_str().cmp(&b["_id"].as_str());
        score(b).total_cmp(&score(a)).then_with(by_id)
    });
    let shown = hits.iter().map(|hit| {
        let more = [&hit["fields"], &hit["highlight"]];
        let more = more.into_iter().filter(|more| !more.is_null());
        let shown = [&hit["_id"], &hit["_score"]].into_iter().chain(more);
        shown.cloned().collect::<Value>()
    });
    shown.collect()
}

async fn queries(name: &str, queries: Vec<Value>) -> Vec<Value> {
    let bodies = queries.into_iter().map(|query| json!({ "query": query }));
    answers(name, bodies.collect()).await
}

fn typed(text: &str, fields: &[&str]) -> Value {
    json!({"multi_match": {"query": text, "type": "bool_prefix", "fields": fields}})
}

#[tokio::test]
async fn parameters() {
    let mut said = Vec::new();
    for (param, value) in [
        ("max_shingle_size", json!(2)),
        ("max_shingle_size", json!(4)),
        ("max_shingle_size", json!("3")),
        ("max_shingle_size", json!(1)),
        ("max_shingle_size", json!(5)),
        ("max_shingle_size", json!(null)),
        ("max_shingle_size", json!("x")),
        ("analyzer", json!("english")),
        ("analyzer", json!("nope")),
        ("search_analyzer", json!("simple")),
        ("search_quote_analyzer", json!("simple")),
        ("index", json!(false)),
        ("index", json!(true)),
        ("store", json!(true)),
        ("doc_values", json!(true)),
        ("doc_values", json!(false)),
        ("doc_values", json!(null)),
        ("similarity", json!("boolean")),
        ("index_options", json!("docs")),
        ("index_options", json!("offsets")),
        ("index_options", json!("x")),
        ("norms", json!(false)),
        ("term_vector", json!("yes")),
        ("meta", json!({"unit": "words"})),
        ("copy_to", json!("g")),
        ("fields", json!({"k": {"type": "keyword"}})),
        ("fields", json!({"_2gram": {"type": "keyword"}})),
        ("fields", json!({"_index_prefix": {"type": "keyword"}})),
        ("null_value", json!("x")),
        ("ignore_above", json!(3)),
        ("position_increment_gap", json!(3)),
        ("fielddata", json!(true)),
        ("index_phrases", json!(true)),
        ("index_prefixes", json!({})),
        ("eager_global_ordinals", json!(true)),
        ("bogus", json!(1)),
    ] {
        let name = unique_name("as-you-type");
        let field = json!({"type": TYPE, param: value});
        let body = json!({"mappings": {"properties": {"f": field}}}).to_string();
        let created = call("PUT", &format!("/{name}"), Some(&body)).await;
        let answer = if created.0 == StatusCode::OK {
            let shown = ok("GET", &format!("/{name}/_mapping"), None).await;
            shown[&name]["mappings"]["properties"]["f"].clone()
        } else {
            refusal(&created.1)
        };
        delete_index_quietly(&name).await;
        said.push(json!([field, answer]));
    }
    assert_json_snapshot!(said);
}

#[tokio::test]
async fn updates_of_the_mapping_and_documents_that_do_not_fit() {
    let name = index().await;
    let mut said = Vec::new();
    for (field, definition) in [
        ("f", json!({"type": TYPE})),
        ("f", json!({"type": TYPE, "max_shingle_size": 4})),
        ("f", json!({"type": TYPE, "analyzer": "english"})),
        ("f", json!({"type": TYPE, "search_analyzer": "english"})),
        ("f", json!({"type": "text"})),
        (
            "f",
            json!({"type": TYPE, "fields": {"k": {"type": "keyword"}}}),
        ),
        (
            "docs",
            json!({"type": TYPE, "max_shingle_size": 4, "norms": true, "index_options": "docs"}),
        ),
    ] {
        let body = json!({"properties": {field: definition}}).to_string();
        let answer = call("PUT", &format!("/{name}/_mapping"), Some(&body)).await;
        let result = if answer.0.is_success() {
            "fits".into()
        } else {
            refusal(&answer.1)
        };
        said.push(json!([field, definition, result]));
    }
    for document in [
        json!({"f": {"a": 1}}),
        json!({"f": [{"a": 1}]}),
        json!({"f": [["a"], "b"]}),
        json!({"off": "quick"}),
    ] {
        let answer = call(
            "PUT",
            &format!("/{name}/_doc/9"),
            Some(&document.to_string()),
        )
        .await;
        let result = if answer.0.is_success() {
            "fits".into()
        } else {
            refusal(&answer.1)
        };
        said.push(json!([document, result]));
    }
    delete_index_quietly(&name).await;
    assert_json_snapshot!(said);
}

#[tokio::test]
async fn what_somebody_types() {
    let name = index().await;
    let mut asked = Vec::new();
    for text in [
        "q",
        "quick",
        "quick br",
        "quick brown",
        "quick brown f",
        "brown fox j",
        "brown fox jumps over",
        "the la",
        "fox quick",
        "",
        "silver",
        "internationalization-of",
        "antidisestablishmenta",
        "7",
        "tru",
    ] {
        asked.push(typed(text, &TYPED));
    }
    for (text, fields) in [
        (
            "quick brown f",
            ["docs", "docs._2gram", "docs._3gram", "docs._4gram"],
        ),
        ("brown fo", ["k.s", "k.s._2gram", "k.s._3gram", "k"]),
        (
            "quick brown f",
            ["alias", "alias._2gram", "alias._3gram", "nope"],
        ),
        ("alpha be", ["copied", "copied._2gram", "o.f", "o.f._2gram"]),
        ("quick brown", ["f^3", "f._2gram^2", "f._3gram", "f._4gram"]),
        ("quick brown f", ["f*", "o*", "k*", "f._index_prefix"]),
    ] {
        asked.push(typed(text, &fields));
    }
    let nested = typed("one tw", &["x.f", "x.f._2gram"]);
    asked.push(json!({"nested": {"path": "x", "query": nested}}));
    asked.push(json!({"multi_match": {"query": "quick brown", "fields": ["*"]}}));
    let said = queries(&name, asked).await;
    delete_index_quietly(&name).await;
    assert_json_snapshot!(said);
}

#[tokio::test]
async fn phrases_and_prefixes() {
    let name = index().await;
    let mut asked = Vec::new();
    for text in [
        "quick",
        "quick brown",
        "quick brown fox",
        "brown fox jumps over",
        "fox quick",
        "quick bro",
        "the la",
        "",
    ] {
        for field in PARTS {
            for kind in [
                "match",
                "match_phrase",
                "match_phrase_prefix",
                "match_bool_prefix",
                "prefix",
            ] {
                asked.push(json!({kind: {field: text}}));
            }
        }
        for field in ["gaps", "docs", "k.s"] {
            for kind in ["match_phrase", "match_phrase_prefix", "prefix"] {
                asked.push(json!({kind: {field: text}}));
            }
        }
    }
    let said = queries(&name, asked).await;
    delete_index_quietly(&name).await;
    assert_json_snapshot!(said);
}

#[tokio::test]
async fn synonyms_and_gaps() {
    let name = index().await;
    let mut asked = Vec::new();
    for field in ["same", "sought", "gaps", "gaps._2gram"] {
        for text in [
            "ny",
            "car in ny",
            "new yo",
            "auto in new york",
            "quick the brown",
            "the end of the",
            "brown of",
        ] {
            for kind in ["match_phrase", "match_phrase_prefix", "match_bool_prefix"] {
                asked.push(json!({kind: {field: text}}));
            }
        }
    }
    let said = queries(&name, asked).await;
    delete_index_quietly(&name).await;
    assert_json_snapshot!(said);
}

#[tokio::test]
async fn other_queries() {
    let name = index().await;
    let mut asked = Vec::new();
    for field in PARTS {
        for (kind, value) in [
            ("term", json!("quick brown")),
            ("terms", json!(["brown", "quick brown"])),
            (
                "prefix",
                json!({"value": "QUICK", "case_insensitive": true}),
            ),
            ("prefix", json!("quick brown fox jumps over")),
            ("wildcard", json!("qui*")),
            ("regexp", json!("quick.*")),
            ("fuzzy", json!("quikc")),
            ("range", json!({"gte": "quick"})),
            ("match", json!({"query": "quikc brown", "fuzziness": 1})),
            (
                "match",
                json!({"query": "quick brown fox", "operator": "and"}),
            ),
            (
                "match",
                json!({"query": "Quick Brown", "analyzer": "keyword"}),
            ),
            ("match_phrase", json!({"query": "quick fox", "slop": 2})),
            (
                "match_phrase",
                json!({"query": "quick brown fox", "analyzer": "gaps"}),
            ),
            (
                "match_phrase_prefix",
                json!({"query": "quick fo", "slop": 2}),
            ),
            (
                "match_phrase_prefix",
                json!({"query": "quick brown fox ju", "max_expansions": 1}),
            ),
        ] {
            asked.push(json!({kind: {field: value}}));
        }
        asked.push(json!({"exists": {"field": field}}));
        for text in ["quick brow*", "\"quick brown fox\"", "qui\\*", "q*k"] {
            asked.push(json!({"query_string": {"query": text, "fields": [field]}}));
        }
        asked.push(
            json!({"simple_query_string": {"query": "\"quick brown\" | brow*", "fields": [field]}}),
        );
    }
    for field in ["docs", "docs._2gram", "off._2gram"] {
        asked.push(json!({"exists": {"field": field}}));
        asked.push(json!({"term": {field: "quick brown"}}));
    }
    let said = queries(&name, asked).await;
    delete_index_quietly(&name).await;
    assert_json_snapshot!(said);
}

#[tokio::test]
async fn highlights_fields_and_sorts() {
    let name = index().await;
    let mut asked = Vec::new();
    for text in ["quick bro", "fox jumps"] {
        for field in PARTS {
            asked.push(json!({"query": typed(text, &TYPED), "highlight": {"fields": {field: {}}}}));
            let phrase = json!({"match_phrase": {"f": text}});
            asked.push(json!({"query": phrase, "highlight": {"fields": {field: {}}}}));
        }
        asked.push(json!({"query": typed(text, &TYPED), "highlight": {"fields": {"f*": {}}}}));
    }
    for field in PARTS {
        asked.push(json!({"sort": [field]}));
        asked.push(json!({"aggs": {"x": {"terms": {"field": field}}}}));
        asked.push(json!({"docvalue_fields": [field]}));
        asked.push(json!({"fields": [field]}));
    }
    let said = answers(&name, asked).await;
    delete_index_quietly(&name).await;
    assert_json_snapshot!(said);
}

#[tokio::test]
async fn what_an_index_says_of_the_type() {
    let name = index().await;
    let mut said = Vec::new();
    for path in [
        "_field_caps?fields=f*,docs*,k*",
        "_mapping/field/f*",
        "_mapping/field/f._2gram,k.s",
    ] {
        let answer = ok("GET", &format!("/{name}/{path}"), None).await;
        let answer = answer.get("fields").unwrap_or_else(|| &answer[&name]);
        said.push(json!([path, answer]));
    }
    for field in [
        "f",
        "f._2gram",
        "f._index_prefix",
        "gaps._2gram",
        "gaps._index_prefix",
        "same._2gram",
    ] {
        let body = json!({"field": field, "text": "the car of ny"}).to_string();
        let answer = ok("POST", &format!("/{name}/_analyze"), Some(&body)).await;
        said.push(json!([field, answer]));
    }
    delete_index_quietly(&name).await;
    assert_json_snapshot!(said);
}
