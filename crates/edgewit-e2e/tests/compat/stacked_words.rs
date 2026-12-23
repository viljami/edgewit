//! Queries on words of which some share a place or span several: synonyms, parts of words, pairs and starts of words, as
//! OpenSearch 3.10.1 answers them.
//! <https://docs.opensearch.org/3.10/analyzers/token-filters/synonym-graph/>

use std::fmt::Write as _;

use insta::assert_json_snapshot;
use rstest::rstest;
use serde_json::{Value, json};

use crate::transcript::Transcript;

/// `t` is indexed word by word and searched as each query says; `syn`, `parts`, `pairs` and `starts` have stacked words
/// in the index.
pub fn body() -> Value {
    json!({
        "settings": {
            "number_of_shards": 1, "number_of_replicas": 0,
            "analysis": {
                "filter": {
                    "flat": {"type": "synonym", "synonyms": ["ny, new york", "fast, quick"]},
                    "graph": {"type": "synonym_graph", "synonyms": ["ny, new york, big apple pie", "fast, quick", "wi fi => wifi"]},
                    "parts": {"type": "word_delimiter_graph", "catenate_all": true, "preserve_original": true},
                    "pairs": {"type": "shingle"},
                    "starts": {"type": "edge_ngram", "min_gram": 1, "max_gram": 3},
                    "few": {"type": "stop", "stopwords": ["the", "a"]},
                },
                "analyzer": {
                    "words": {"tokenizer": "whitespace", "filter": ["lowercase"]},
                    "flat": {"tokenizer": "whitespace", "filter": ["lowercase", "flat"]},
                    "graph": {"tokenizer": "whitespace", "filter": ["lowercase", "graph"]},
                    "graph_stop": {"tokenizer": "whitespace", "filter": ["lowercase", "graph", "few"]},
                    "parts": {"tokenizer": "whitespace", "filter": ["lowercase", "parts"]},
                    "pairs": {"tokenizer": "whitespace", "filter": ["lowercase", "pairs"]},
                    "starts": {"tokenizer": "whitespace", "filter": ["lowercase", "starts"]},
                },
            },
        },
        "mappings": {"properties": {
            "t": {"type": "text", "analyzer": "words"},
            "syn": {"type": "text", "analyzer": "flat", "search_analyzer": "words"},
            "parts": {"type": "text", "analyzer": "parts"},
            "pairs": {"type": "text", "analyzer": "pairs"},
            "starts": {"type": "text", "analyzer": "starts", "search_analyzer": "words"},
            "k": {"type": "keyword"},
        }},
    })
}

const TEXTS: [&str; 10] = [
    "a fast train to ny",
    "the quick train to new york",
    "new trains in york",
    "big apple pie and a quick coffee",
    "Wi-Fi in the big apple",
    "wifi on the fast train",
    "york is new",
    "ny ny",
    "pie",
    "the wi fi of new york new york",
];

async fn with_documents(prefix: &str) -> Transcript {
    let mut t = Transcript::create(prefix, &body()).await;
    let mut bulk = String::new();
    for (id, text) in TEXTS.iter().enumerate() {
        let document = json!({"t": text, "syn": text, "parts": text, "pairs": text, "starts": text, "k": text});
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{id}\"}}}}\n{document}").unwrap();
    }
    t.setup("POST", "/{index}/_bulk?refresh=true", &bulk).await;
    t
}

/// The hits of a query with their scores and marks, or its error; and what it is in Lucene, but for those that Edgewit
/// shows by their name. OpenSearch marks fewer words for a `cross_fields` query with a phrase in it (spec §8.3).
async fn found(t: &mut Transcript, query: &Value) -> Value {
    let body = json!({"query": query}).to_string();
    let path = "/{index}/_validate/query?explain=true";
    let explained = t.send("POST", path, Some(&body)).await;
    let highlight = json!({"fields": {"*": {"number_of_fragments": 0}}});
    let body = json!({"query": query, "highlight": highlight}).to_string();
    let answer = t.send("POST", "/{index}/_search", Some(&body)).await;
    let Some(hits) = answer["hits"]["hits"].as_array() else {
        return json!({"query": query, "error": answer["error"]["root_cause"][0]["reason"]});
    };
    let shown = query.to_string();
    let is_cross = shown.contains("cross_fields");
    let is_named = shown.contains("multi_match") || shown.contains("query_string");
    let line = |hit: &Value| {
        let marks = hit["highlight"].as_object();
        let marks = marks.map(|marks| {
            marks
                .values()
                .map(|marks| marks[0].clone())
                .collect::<Vec<_>>()
        });
        json!([hit["_id"], hit["_score"], marks.filter(|_| !is_cross)])
    };
    json!({
        "query": query,
        "is": if is_named { &Value::Null } else { &explained["explanations"][0]["explanation"] },
        "hits": hits.iter().map(line).collect::<Vec<_>>(),
    })
}

/// `match` on `t` with `settings`.
fn words(query: &str, analyzer: &str, settings: Value) -> Value {
    on_t("match", query, analyzer, settings)
}

fn on_t(kind: &str, query: &str, analyzer: &str, mut settings: Value) -> Value {
    settings["query"] = json!(query);
    settings["analyzer"] = json!(analyzer);
    json!({kind: {"t": settings}})
}

#[rstest]
#[case::synonyms("synonyms", vec![
    words("fast", "flat", json!({})),
    words("fast train", "flat", json!({})),
    words("fast train", "flat", json!({"operator": "and"})),
    words("fast", "graph", json!({"boost": 2.5})),
    words("fast train to ny", "flat", json!({"operator": "and"})),
    words("fast train ny", "graph", json!({})),
    words("fast train ny", "graph", json!({"operator": "and"})),
    words("new york", "graph", json!({})),
    words("ny", "graph", json!({"boost": 2.5})),
    words("ny train", "graph", json!({"minimum_should_match": 2})),
    words("ny train", "graph", json!({"auto_generate_synonyms_phrase_query": false})),
    words("ny train", "graph", json!({"auto_generate_synonyms_phrase_query": false, "operator": "and"})),
    words("wi fi train", "graph", json!({"operator": "and"})),
    words("ny ny", "graph", json!({})),
    words("fast fast", "flat", json!({})),
    words("the ny", "graph_stop", json!({"operator": "and"})),
    words("fast", "graph", json!({"fuzziness": 1})),
    words("fast trian ny", "graph", json!({"fuzziness": 1})),
])]
#[case::phrases("phrases", vec![
    on_t("match_phrase", "fast", "flat", json!({})),
    on_t("match_phrase", "fast train", "flat", json!({})),
    on_t("match_phrase", "fast to", "flat", json!({"slop": 1})),
    on_t("match_phrase", "ny", "graph", json!({})),
    on_t("match_phrase", "to ny", "graph", json!({"boost": 2.5})),
    on_t("match_phrase", "fast train to ny", "graph", json!({})),
    on_t("match_phrase", "quick ny", "graph", json!({"slop": 3})),
    on_t("match_phrase", "big apple pie quick", "graph", json!({"slop": 2})),
    on_t("match_phrase", "fast the ny", "graph_stop", json!({})),
    on_t("match_phrase", "wi-fi on", "parts", json!({})),
    on_t("match_phrase", "ny ny", "graph", json!({})),
])]
#[case::phrase_prefixes("phrase-prefixes", vec![
    on_t("match_phrase_prefix", "fa", "flat", json!({})),
    on_t("match_phrase_prefix", "fast", "flat", json!({"boost": 2.5})),
    on_t("match_phrase_prefix", "fast tr", "flat", json!({})),
    on_t("match_phrase_prefix", "to ny", "graph", json!({})),
    on_t("match_phrase_prefix", "quick ny", "graph", json!({"slop": 3})),
    on_t("match_phrase_prefix", "ny n", "graph", json!({"max_expansions": 1})),
    on_t("match_phrase_prefix", "to n", "graph", json!({"max_expansions": 1})),
])]
#[case::starts("starts", vec![
    on_t("match_bool_prefix", "fast tr", "flat", json!({})),
    on_t("match_bool_prefix", "tr fast", "flat", json!({})),
    on_t("match_bool_prefix", "fast", "flat", json!({})),
    on_t("match_bool_prefix", "train ny", "graph", json!({"operator": "and"})),
    on_t("match_bool_prefix", "ny tr", "graph", json!({})),
    on_t("match_bool_prefix", "ny tr ", "graph", json!({})),
])]
#[case::stacked_in_the_index("index", vec![
    json!({"match": {"syn": "york"}}),
    json!({"match_phrase": {"syn": "to new york"}}),
    json!({"match_phrase": {"syn": "quick train"}}),
    json!({"match_phrase": {"syn": {"query": "ny train", "analyzer": "graph", "slop": 2}}}),
    json!({"match": {"parts": "wi-fi"}}),
    json!({"match": {"parts": "wifi"}}),
    json!({"match_phrase": {"parts": "wi-fi in"}}),
    json!({"match": {"pairs": "new york"}}),
    json!({"match": {"pairs": {"query": "new york is", "operator": "and"}}}),
    json!({"match_phrase": {"pairs": "new york"}}),
    json!({"match": {"starts": "tr"}}),
    json!({"match_phrase": {"starts": "qu tr"}}),
])]
#[case::several_fields("fields", vec![
    json!({"multi_match": {"query": "fast ny", "analyzer": "graph", "fields": ["t", "syn^2"]}}),
    json!({"multi_match": {"query": "fast ny", "analyzer": "graph", "fields": ["t", "syn"], "type": "most_fields", "operator": "and"}}),
    json!({"multi_match": {"query": "fast ny", "analyzer": "graph", "fields": ["t", "syn"], "type": "phrase", "slop": 3}}),
    json!({"multi_match": {"query": "fast tr", "analyzer": "flat", "fields": ["t", "syn"], "type": "phrase_prefix"}}),
    json!({"multi_match": {"query": "fast tr", "analyzer": "flat", "fields": ["t", "syn"], "type": "bool_prefix"}}),
    json!({"multi_match": {"query": "fast train", "analyzer": "flat", "fields": ["t", "syn"], "type": "cross_fields"}}),
    json!({"multi_match": {"query": "fast train", "analyzer": "flat", "fields": ["t", "syn^3"], "type": "cross_fields", "operator": "and"}}),
    json!({"multi_match": {"query": "to ny", "analyzer": "graph", "fields": ["t", "syn"], "type": "cross_fields", "operator": "and"}}),
    json!({"multi_match": {"query": "to ny", "analyzer": "graph", "fields": ["t"], "auto_generate_synonyms_phrase_query": false}}),
])]
#[case::strings("strings", vec![
    json!({"query_string": {"query": "fast ny", "analyzer": "graph", "fields": ["t"]}}),
    json!({"query_string": {"query": "fast AND ny", "analyzer": "graph", "fields": ["t"]}}),
    json!({"query_string": {"query": "\"to ny\"", "analyzer": "graph", "fields": ["t", "syn"]}}),
    json!({"query_string": {"query": "\"quick ny\"~3 -coffee", "analyzer": "graph", "fields": ["t"]}}),
    json!({"query_string": {"query": "ny", "analyzer": "graph", "fields": ["t"], "auto_generate_synonyms_phrase_query": false}}),
    json!({"simple_query_string": {"query": "fast + ny", "analyzer": "graph", "fields": ["t"]}}),
    json!({"simple_query_string": {"query": "\"to ny\"", "analyzer": "graph", "fields": ["t"]}}),
    json!({"simple_query_string": {"query": "ny", "analyzer": "graph", "fields": ["t"], "auto_generate_synonyms_phrase_query": false}}),
])]
#[case::combined("combined", vec![
    json!({"bool": {"must": [words("fast ny", "graph", json!({}))], "must_not": [words("wi fi", "graph", json!({}))]}}),
    json!({"bool": {"should": [words("fast", "flat", json!({})), words("fast", "flat", json!({}))]}}),
    json!({"bool": {"should": [on_t("match_phrase", "to ny", "graph", json!({})), {"term": {"t": "to"}}], "minimum_should_match": 2}}),
    json!({"bool": {"filter": [on_t("match_phrase", "to ny", "graph", json!({}))]}}),
    json!({"constant_score": {"filter": words("ny", "graph", json!({}))}}),
])]
#[case::keywords("keywords", vec![
    json!({"match": {"k": {"query": "pie", "analyzer": "words"}}}),
    json!({"match_phrase": {"k": {"query": "a pie", "analyzer": "words"}}}),
    json!({"match_phrase": {"k": {"query": "to ny", "analyzer": "graph"}}}),
])]
#[tokio::test]
async fn queries_find(#[case] name: &str, #[case] queries: Vec<Value>) {
    let mut t = with_documents(&format!("stacked-{name}")).await;
    let mut answers = Vec::new();
    for query in &queries {
        answers.push(found(&mut t, query).await);
    }
    t.finish().await;

    insta::with_settings!({snapshot_suffix => name}, {
        assert_json_snapshot!(answers);
    });
}

/// An explanation as lines, each part of a value one space further in. The last digits of a part may differ.
fn lines(explanation: &Value, depth: usize, into: &mut Vec<String>) {
    let value = explanation["value"].as_f64().unwrap();
    let description = explanation["description"].as_str().unwrap();
    into.push(format!("{}{value:.4} {description}", " ".repeat(depth)));
    for detail in explanation["details"].as_array().unwrap() {
        lines(detail, depth + 1, into);
    }
}

/// How a score comes about, for the kinds of clause that only stacked words make.
#[tokio::test]
async fn scores_are_explained() {
    let mut t = with_documents("stacked-explain").await;
    let queries = [
        (1, words("fast train", "flat", json!({}))),
        (1, words("ny", "graph", json!({}))),
        (0, on_t("match_phrase", "fast train", "flat", json!({}))),
        (
            0,
            on_t("match_phrase", "to ny", "graph", json!({"boost": 2.5})),
        ),
        (
            0,
            on_t(
                "match_phrase_prefix",
                "fast tr",
                "flat",
                // OpenSearch puts several words that start so in the order of a hash that changes when it restarts.
                json!({"boost": 2.5, "max_expansions": 1}),
            ),
        ),
        (
            7,
            json!({"match": {"syn": {"query": "york", "boost": 2.5}}}),
        ),
    ];
    let mut explained = Vec::new();
    for (id, query) in queries {
        let body = json!({"query": query}).to_string();
        let path = format!("/{{index}}/_explain/{id}");
        let answer = t.send("POST", &path, Some(&body)).await;
        let mut tree = vec![format!("{query} on {id}")];
        lines(&answer["explanation"], 0, &mut tree);
        explained.push(tree);
    }
    t.finish().await;

    assert_json_snapshot!(explained);
}
