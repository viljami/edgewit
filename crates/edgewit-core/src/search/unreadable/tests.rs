//! What OpenSearch 3.10.1 answers to queries whose text a `delimited_payload` cannot read.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    analysis::{definitions::Definitions, differences::Differences, registry::Analyzers},
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    error::{ErrorKind, IndexError},
    json_tree,
    mapping::Mappings,
    search::{
        compile::{self, Context},
        query,
    },
};

/// Compiles `body` on an index whose field `p` has payloads, and whose fields `p2` and `c` too.
fn compiled(body: &Value) -> Result<(), IndexError> {
    let dir = tempfile::tempdir().unwrap();
    let catalog = std::sync::Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    let mut definitions = Definitions::default();
    definitions.set("analyzer.a.tokenizer", &json!("whitespace"));
    definitions.set("analyzer.a.filter", &json!("delimited_payload"));
    let analyzers = Analyzers::build(&definitions, Differences::ANY).unwrap();
    let mut meta = IndexMeta::new("a").unwrap();
    let payloads = json!({"type": "text", "analyzer": "a"});
    meta.mappings = Mappings::parse(&json!({"properties": {
        "p": payloads, "p2": payloads, "t": {"type": "text"}, "k": {"type": "keyword"},
        "c": {"type": "completion", "analyzer": "a"},
        "quoted": {"type": "text", "search_quote_analyzer": "a"},
        "spoken": {"type": "text", "analyzer": "a", "search_quote_analyzer": "standard"},
    }}))
    .unwrap();
    meta.mappings.bind(&analyzers).unwrap();
    engine.catalog().create(meta).unwrap();
    let (meta, shard) = engine.index_for("a", "0").unwrap();
    let searcher = shard.searcher();
    let ctx = Context::of((&meta, &shard), &searcher, 0);
    let query = query::parse(&json_tree::parse(&body.to_string()).unwrap()).unwrap();
    compile::compile(&query, &ctx).map(drop)
}

const NO_NUMBER: &str = "For input string: \"x\"";

#[rstest]
#[case::a_match(json!({"match": {"p": "a|x"}}))]
#[case::lenient(json!({"match": {"p": {"query": "a|x", "lenient": true}}}))]
#[case::like_words(json!({"match": {"p": {"query": "a|x", "fuzziness": 1}}}))]
#[case::named_analyzer(json!({"match": {"t": {"query": "a|x", "analyzer": "a"}}}))]
#[case::named_for_a_keyword(json!({"match": {"k": {"query": "a|x", "analyzer": "a"}}}))]
#[case::completion(json!({"match": {"c": "a|x"}}))]
#[case::phrase(json!({"match_phrase": {"p": "a|x b"}}))]
#[case::phrase_of_a_field(json!({"match_phrase": {"quoted": "a|x b"}}))]
#[case::phrase_of_a_completion(json!({"match_phrase": {"c": "a|x b"}}))]
#[case::phrase_of_a_keyword(json!({"match_phrase": {"k": {"query": "a|x b", "analyzer": "a"}}}))]
#[case::phrase_prefix(json!({"match_phrase_prefix": {"p": "b a|x"}}))]
#[case::phrase_prefix_of_a_completion(json!({"match_phrase_prefix": {"c": "a|x b"}}))]
#[case::phrase_prefix_of_a_keyword(json!({"match_phrase_prefix": {"k": {"query": "a|x b", "analyzer": "a"}}}))]
#[case::bool_prefix(json!({"match_bool_prefix": {"p": "a|x b"}}))]
#[case::fields(json!({"multi_match": {"query": "a|x", "fields": ["t", "p"]}}))]
#[case::cross_fields(json!({"multi_match": {"query": "a|x", "fields": ["p", "p2"], "type": "cross_fields"}}))]
#[case::combined_fields(json!({"combined_fields": {"query": "a|x", "fields": ["p", "p2"]}}))]
#[case::text(json!({"query_string": {"query": "p:a|x"}}))]
#[case::text_with_a_minimum(json!({"query_string": {"query": "a|x b", "fields": ["p"], "minimum_should_match": 1}}))]
#[case::intervals(json!({"intervals": {"p": {"match": {"query": "a|x"}}}}))]
#[case::clauses(json!({"bool": {"should": [{"match": {"t": "a"}}, {"match": {"p": "a|x"}}]}}))]
fn refused(#[case] body: Value) {
    let error = compiled(&body).unwrap_err();
    assert_eq!(
        (error.kind, error.reason),
        (
            ErrorKind::QueryShardException,
            format!("failed to create query: {NO_NUMBER}")
        )
    );
    let cause = error.detail.unwrap().caused_by.unwrap();
    assert_eq!(
        (cause.kind, cause.reason.as_str()),
        (ErrorKind::NumberFormatException, NO_NUMBER)
    );
}

/// `more_like_this` gives the reason alone.
#[rstest]
#[case::like("like")]
#[case::unlike("unlike")]
fn like_a_text(#[case] param: &str) {
    let mut asked = json!({"fields": ["p"], "like": "a"});
    asked[param] = json!("a|x");
    let error = compiled(&json!({"more_like_this": asked})).unwrap_err();
    assert_eq!(
        (error.kind, error.reason.as_str()),
        (ErrorKind::NumberFormatException, NO_NUMBER)
    );
}

#[rstest]
#[case::numbers(json!({"match": {"p": "a|1.5 b"}}))]
#[case::no_payload(json!({"match": {"p": "a b"}}))]
#[case::another_field(json!({"match": {"t": "a|x"}}))]
#[case::words_of_a_quoted_field(json!({"match": {"quoted": "a|x"}}))]
#[case::another_analyzer(json!({"match": {"p": {"query": "a|x", "analyzer": "standard"}}}))]
#[case::another_analyzer_for_a_completion(json!({"match": {"c": {"query": "a|x", "analyzer": "standard"}}}))]
#[case::phrase_of_a_spoken_field(json!({"multi_match": {"query": "a|x b", "fields": ["spoken"], "type": "phrase"}}))]
#[case::one_term(json!({"term": {"p": "a|x"}}))]
#[case::no_field(json!({"match": {"gone": "a|x"}}))]
fn read(#[case] body: Value) {
    assert_eq!(compiled(&body), Ok(()));
}
