//! The `text` field parameters `search_quote_analyzer` and `position_increment_gap`, and the `quote_analyzer` of
//! `query_string`, as OpenSearch 3.10.1 answers them.
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/text/#parameters>

use insta::assert_json_snapshot;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    analyzed::places,
    call::ok,
    index::{delete_index_quietly, put_index, unique_name},
    transcript::Transcript,
};

/// The body of an index with the `mapping` of its field `t`, and the analyzers `named` besides `words`.
fn index_with(named: &[&str], mapping: &Value) -> Value {
    let mut analyzers = json!({"words": {"tokenizer": "whitespace"}});
    for name in named {
        analyzers[name] = json!({"tokenizer": "letter"});
    }
    json!({
        "settings": {"number_of_replicas": 0, "analysis": {"analyzer": analyzers}},
        "mappings": {"properties": {"t": mapping}},
    })
}

/// `GET /{index}/_mapping` names the analyzers of a field when they differ.
#[rstest]
#[case::quote_analyzer(&[], json!({"type": "text", "search_quote_analyzer": "words"}), json!({"type": "text", "analyzer": "default", "search_analyzer": "default", "search_quote_analyzer": "words"}))]
#[case::quote_analyzer_as_search(&[], json!({"type": "text", "search_analyzer": "words", "search_quote_analyzer": "words"}), json!({"type": "text", "analyzer": "default", "search_analyzer": "words"}))]
#[case::quote_analyzer_beside_an_analyzer(&[], json!({"type": "text", "analyzer": "words", "search_quote_analyzer": "standard"}), json!({"type": "text", "analyzer": "words", "search_analyzer": "words", "search_quote_analyzer": "standard"}))]
#[case::three_analyzers(&[], json!({"type": "text", "analyzer": "words", "search_analyzer": "standard", "search_quote_analyzer": "words"}), json!({"type": "text", "analyzer": "words", "search_analyzer": "standard", "search_quote_analyzer": "words"}))]
#[case::quote_analyzer_as_all(&[], json!({"type": "text", "analyzer": "words", "search_quote_analyzer": "words"}), json!({"type": "text", "analyzer": "words"}))]
#[case::quote_analyzer_by_default(&[], json!({"type": "text", "search_quote_analyzer": "default"}), json!({"type": "text"}))]
#[case::index_quotes(&["default_search_quoted"], json!({"type": "text"}), json!({"type": "text", "analyzer": "default", "search_analyzer": "default"}))]
#[case::index_quotes_an_analyzer(&["default_search_quoted"], json!({"type": "text", "analyzer": "words"}), json!({"type": "text", "analyzer": "words", "search_analyzer": "words"}))]
#[case::index_quotes_and_searches(&["default_search_quoted", "default_search"], json!({"type": "text", "analyzer": "words"}), json!({"type": "text", "analyzer": "words", "search_analyzer": "default_search"}))]
#[case::index_quotes_a_search_analyzer(&["default_search_quoted"], json!({"type": "text", "search_analyzer": "words"}), json!({"type": "text", "analyzer": "default", "search_analyzer": "words"}))]
#[case::index_quotes_but_not_here(&["default_search_quoted"], json!({"type": "text", "search_quote_analyzer": "words"}), json!({"type": "text", "analyzer": "default", "search_analyzer": "default", "search_quote_analyzer": "words"}))]
#[case::index_quotes_named(&["default_search_quoted"], json!({"type": "text", "search_quote_analyzer": "default_search_quoted"}), json!({"type": "text", "analyzer": "default", "search_analyzer": "default"}))]
#[case::index_searches(&["default_search"], json!({"type": "text"}), json!({"type": "text", "analyzer": "default"}))]
#[case::index_searches_with_a_quote_analyzer(&["default_search"], json!({"type": "text", "search_quote_analyzer": "words"}), json!({"type": "text", "analyzer": "default", "search_analyzer": "default_search", "search_quote_analyzer": "words"}))]
#[case::gap(&[], json!({"type": "text", "position_increment_gap": 0}), json!({"type": "text", "position_increment_gap": 0}))]
#[case::gap_as_a_string(&[], json!({"type": "text", "position_increment_gap": "7"}), json!({"type": "text", "position_increment_gap": 7}))]
#[case::gap_as_a_fraction(&[], json!({"type": "text", "position_increment_gap": 3.0}), json!({"type": "text", "position_increment_gap": 3}))]
#[case::gap_of_the_analyzer(&[], json!({"type": "text", "position_increment_gap": -1}), json!({"type": "text"}))]
#[case::gap_of_the_analyzer_without_an_index(&[], json!({"type": "text", "position_increment_gap": -1, "index": false}), json!({"type": "text", "index": false}))]
#[case::multi_field(&[], json!({"type": "text", "fields": {"q": {"type": "text", "position_increment_gap": 4, "search_quote_analyzer": "words"}}}), json!({"type": "text", "fields": {"q": {"type": "text", "analyzer": "default", "search_analyzer": "default", "search_quote_analyzer": "words", "position_increment_gap": 4}}}))]
#[tokio::test]
async fn mappings_show(#[case] named: &[&str], #[case] mapping: Value, #[case] expected: Value) {
    let index = unique_name("text-parameters");
    let created = put_index(&index, Some(&index_with(named, &mapping))).await;
    assert_eq!(created.status(), 200);

    let shown = ok("GET", &format!("/{index}/_mapping"), None).await;

    delete_index_quietly(&index).await;
    assert_eq!(shown[&index]["mappings"]["properties"]["t"], expected);
}

#[rstest]
#[case::quote_analyzer_unknown(json!({"type": "text", "search_quote_analyzer": "nope"}), "mapper_parsing_exception | Failed to parse mapping [_doc]: analyzer [nope] has not been configured in mappings | Failed to parse mapping [_doc]: analyzer [nope] has not been configured in mappings")]
#[case::quote_analyzer_null(json!({"type": "text", "search_quote_analyzer": null}), "mapper_parsing_exception | Failed to parse mapping [_doc]: [search_quote_analyzer] on mapper [t] of type [text] must not have a [null] value | [search_quote_analyzer] on mapper [t] of type [text] must not have a [null] value")]
#[case::analyzer_null(json!({"type": "text", "analyzer": null}), "mapper_parsing_exception | Failed to parse mapping [_doc]: [analyzer] on mapper [t] of type [text] must not have a [null] value | [analyzer] on mapper [t] of type [text] must not have a [null] value")]
#[case::gap_null(json!({"type": "text", "position_increment_gap": null}), "mapper_parsing_exception | Failed to parse mapping [_doc]: [position_increment_gap] on mapper [t] of type [text] must not have a [null] value | [position_increment_gap] on mapper [t] of type [text] must not have a [null] value")]
#[case::gap_that_is_no_number(json!({"type": "text", "position_increment_gap": "x"}), "mapper_parsing_exception | Failed to parse mapping [_doc]: For input string: \"x\" | Failed to parse mapping [_doc]: For input string: \"x\"")]
#[case::gap_with_a_fraction(json!({"type": "text", "position_increment_gap": 3.7}), "mapper_parsing_exception | Failed to parse mapping [_doc]: 3.7 is not an integer value | Failed to parse mapping [_doc]: 3.7 is not an integer value")]
#[case::gap_that_is_a_flag(json!({"type": "text", "position_increment_gap": true}), "mapper_parsing_exception | Failed to parse mapping [_doc]: For input string: \"true\" | Failed to parse mapping [_doc]: For input string: \"true\"")]
#[case::gap_too_large(json!({"type": "text", "position_increment_gap": 99_999_999_999_i64}), "mapper_parsing_exception | Failed to parse mapping [_doc]: integer overflow | Failed to parse mapping [_doc]: integer overflow")]
#[case::gap_without_positions(json!({"type": "text", "position_increment_gap": 3, "index": false}), "mapper_parsing_exception | Failed to parse mapping [_doc]: Cannot set position_increment_gap on field [t] without positions enabled | Failed to parse mapping [_doc]: Cannot set position_increment_gap on field [t] without positions enabled")]
#[case::gap_of_a_keyword(json!({"type": "keyword", "position_increment_gap": 3}), "mapper_parsing_exception | Failed to parse mapping [_doc]: unknown parameter [position_increment_gap] on mapper [t] of type [keyword] | unknown parameter [position_increment_gap] on mapper [t] of type [keyword]")]
#[tokio::test]
async fn mappings_refused(#[case] mapping: Value, #[case] expected: &str) {
    let index = unique_name("text-parameters");
    let created = put_index(&index, Some(&index_with(&[], &mapping))).await;
    assert_eq!(created.status(), 400);

    let answer: Value = created.json().await.unwrap();

    let error = &answer["error"];
    let shown = [
        &error["type"],
        &error["reason"],
        &error["root_cause"][0]["reason"],
    ];
    let shown = shown.map(|part| part.as_str().unwrap()).join(" | ");
    assert_eq!(shown, expected);
}

fn fields() -> Value {
    json!({
        "settings": {
            "number_of_shards": 1, "number_of_replicas": 0,
            "analysis": {
                "filter": {"cars": {"type": "synonym_graph", "synonyms": ["fast => quick", "fox, brown fox"]}},
                "analyzer": {
                    "stems": {"tokenizer": "standard", "filter": ["lowercase", "porter_stem"]},
                    "cars": {"tokenizer": "standard", "filter": ["lowercase", "cars"]},
                },
            },
        },
        "mappings": {"properties": {
            "text": {"type": "text", "search_analyzer": "stop", "search_quote_analyzer": "standard"},
            "plain": {"type": "text"},
            "tags": {"type": "text", "position_increment_gap": 1, "fields": {
                "joined": {"type": "text", "search_quote_analyzer": "cars", "position_increment_gap": 0},
            }},
        }},
    })
}

async fn with_documents(prefix: &str) -> Transcript {
    let mut t = Transcript::create(prefix, &fields()).await;
    let documents = [
        json!({"text": "The quick brown fox", "plain": "The quick brown fox", "tags": ["one two", "three four"]}),
        json!({"text": "quick brown foxes", "plain": "quick brown foxes", "tags": "two three"}),
        json!({"text": "brown the quick", "plain": "brown the quick", "tags": ["one", "two", "three"]}),
        json!({"text": "Quick fox", "plain": "quick", "tags": ["quick", "brown", "fox"]}),
    ];
    for (id, document) in documents.iter().enumerate() {
        let path = format!("/{{index}}/_doc/{id}?refresh=true");
        t.setup("PUT", &path, &document.to_string()).await;
    }
    t
}

/// Each query with its explanation, and the hits with their scores and highlights.
async fn found(t: &mut Transcript, queries: Vec<Value>) -> Vec<Value> {
    let mut answers = Vec::new();
    for query in queries {
        let explained = json!({"query": query}).to_string();
        let explained = t
            .send(
                "POST",
                "/{index}/_validate/query?explain=true",
                Some(&explained),
            )
            .await;
        let body = json!({"query": query, "highlight": {"fields": {"*": {}}}}).to_string();
        let answer = t.send("POST", "/{index}/_search", Some(&body)).await;
        let hits = answer["hits"]["hits"].as_array().unwrap().iter();
        let hits: Vec<Value> = hits
            .map(|hit| json!([hit["_id"], hit["_score"], hit["highlight"]]))
            .collect();
        answers.push(json!({"query": query, "is": explained["explanations"][0]["explanation"], "hits": hits}));
    }
    answers
}

#[tokio::test]
async fn phrases_have_an_analyzer_of_their_own() {
    let mut t = with_documents("text-parameters-phrases").await;
    let queries = vec![
        json!({"match": {"text": "the quick"}}),
        json!({"match_phrase": {"text": "the quick"}}),
        json!({"match_phrase": {"text": {"query": "the quick", "analyzer": "stop"}}}),
        json!({"match_phrase_prefix": {"text": "the qui"}}),
        json!({"match_bool_prefix": {"text": "the qui"}}),
        json!({"match_phrase": {"tags.joined": "fast fox"}}),
        json!({"match": {"tags.joined": "fast fox"}}),
        json!({"match_phrase_prefix": {"tags.joined": "fast fo"}}),
        json!({"bool": {"must": [{"match_phrase": {"text": "the fox"}}]}}),
    ];

    let found = found(&mut t, queries).await;

    t.finish().await;
    assert_json_snapshot!(found);
}

#[tokio::test]
async fn phrases_in_query_strings_and_on_several_fields() {
    let mut t = with_documents("text-parameters-strings").await;
    let queries = [
        json!({"query_string": {"query": "\"the quick\"", "fields": ["text"]}}),
        json!({"query_string": {"query": "the quick", "fields": ["text"], "type": "phrase"}}),
        json!({"query_string": {"query": "foxes \"brown foxes\"", "fields": ["plain"], "quote_analyzer": "stems"}}),
        json!({"query_string": {"query": "foxes \"brown foxes\"", "fields": ["plain"], "analyzer": "stems"}}),
        json!({"query_string": {
            "query": "the \"fast fox\"", "fields": ["plain", "tags.joined"], "analyzer": "stop", "quote_analyzer": "cars",
        }}),
        json!({"simple_query_string": {"query": "\"the quick\"", "fields": ["text"]}}),
        json!({"multi_match": {"query": "the quick", "fields": ["text", "plain"], "type": "phrase"}}),
        json!({"multi_match": {"query": "the qui", "fields": ["text", "plain"], "type": "phrase_prefix"}}),
        json!({"multi_match": {"query": "the quick", "fields": ["text", "plain"], "type": "cross_fields"}}),
        json!({"query_string": {"query": "fox AND", "quote_analyzer": "nope"}}),
        json!({"query_string": {"query": "fox AND", "analyzer": "nope", "quote_analyzer": "no"}}),
        json!({"simple_query_string": {"query": "", "analyzer": "nope"}}),
    ];
    for query in queries {
        let body = json!({"query": query, "_source": false}).to_string();
        t.send("POST", "/{index}/_search", Some(&body)).await;
    }

    assert_json_snapshot!(t.finish().await, { "[].body.took" => "[took]" });
}

/// Between two values of a field, a phrase needs `slop` for as many positions as the gap has.
#[tokio::test]
async fn phrases_across_two_values() {
    let mut t = with_documents("text-parameters-gaps").await;
    let mut queries = Vec::new();
    for field in ["tags", "tags.joined"] {
        for slop in 0..3 {
            queries.push(json!({"match_phrase": {field: {"query": "two three", "slop": slop}}}));
        }
    }

    let found = found(&mut t, queries).await;

    t.finish().await;
    assert_json_snapshot!(found);
}

#[tokio::test]
async fn analyze_keeps_the_gap_of_a_field() {
    let index = unique_name("text-parameters-analyze");
    assert_eq!(put_index(&index, Some(&fields())).await.status(), 200);
    let path = format!("/{index}/_analyze");
    let text = json!(["one two", "three"]);

    let tags = places(&path, &json!({"field": "tags", "text": text})).await;
    let joined = places(&path, &json!({"field": "tags.joined", "text": text})).await;

    delete_index_quietly(&index).await;
    assert_eq!(tags, ["one 0-3 @0", "two 4-7 @1", "three 8-13 @3"]);
    assert_eq!(joined, ["one 0-3 @0", "two 4-7 @1", "three 8-13 @2"]);
}

/// The analyzers for queries can change, those for documents and the gap cannot.
#[tokio::test]
async fn updates_of_a_field() {
    let mut t = with_documents("text-parameters-updates").await;
    let updates = [
        json!({"tags": {"type": "text", "position_increment_gap": 1, "search_quote_analyzer": "stems"}}),
        json!({"tags": {"type": "text", "position_increment_gap": 1}}),
        json!({"tags": {"type": "text", "position_increment_gap": 2}}),
        json!({"tags": {"type": "text"}}),
        json!({"plain": {"type": "text", "analyzer": "stems", "position_increment_gap": 5}}),
        json!({"plain": {"type": "text", "search_quote_analyzer": "nope"}}),
        json!({"o": {"properties": {"new": {"type": "text", "position_increment_gap": "x"}}}}),
        json!({"o": {"properties": {"new": {"type": "text", "position_increment_gap": 1.5}}}}),
        json!({"o": {"properties": {"new": {"type": "text", "position_increment_gap": 1, "index": false}}}}),
        json!({"o": {"properties": {"new": {"type": "text", "search_analyzer": null}}}}),
    ];
    for fields in updates {
        let body = json!({"properties": fields}).to_string();
        t.send("PUT", "/{index}/_mapping", Some(&body)).await;
        t.send("GET", "/{index}/_mapping", None).await;
    }

    assert_json_snapshot!(t.finish().await);
}
