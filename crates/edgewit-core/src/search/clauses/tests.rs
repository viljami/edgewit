//! How many clauses OpenSearch 3.10.1 counts in a query.

use std::sync::Arc;

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::Counter;
use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    json_tree,
    mapping::Mappings,
    search::{compile::Context, nested::Nesting, query},
    shard::Change,
};

struct Index {
    _dir: tempfile::TempDir,
    engine: Engine,
}

#[fixture]
fn index() -> Index {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("a").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "k": {"type": "keyword"}, "t": {"type": "text"}, "u": {"type": "text"}, "n": {"type": "long"},
        "d": {"type": "date"}, "b": {"type": "boolean"},
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    Index { _dir: dir, engine }
}

fn count(index: &Index, body: &Value) -> usize {
    let (meta, shard) = index.engine.index_for("a", "0").unwrap();
    let searcher = shard.searcher();
    let ctx = Context {
        mappings: &meta.mappings,
        searcher: &searcher,
        schema: shard.schema_fields(),
        now: 0,
        index: "a",
        uuid: "u",
        limits: &meta.settings.limits,
        peers: &[],
        nesting: Nesting::default(),
        shard: shard.number(),
    };
    let query = query::parse(&json_tree::parse(&body.to_string()).unwrap()).unwrap();
    let counter = Counter {
        ctx: &ctx,
        merge: true,
        query_string: false,
    };
    counter.shape(&query, true).unwrap().leaves()
}

fn k(value: &str) -> Value {
    json!({"term": {"k": value}})
}

#[rstest]
#[case::keyword(k("a"), 1)]
#[case::number(json!({"term": {"n": 1}}), 2)]
#[case::date_range(json!({"range": {"d": {"gte": 1}}}), 2)]
#[case::boolean(json!({"term": {"b": true}}), 1)]
#[case::values(json!({"terms": {"k": ["a", "b", "c"]}}), 1)]
#[case::no_value(json!({"terms": {"k": []}}), 0)]
#[case::no_such_field(json!({"term": {"x": 1}}), 0)]
#[case::words(json!({"match": {"t": "a b c a"}}), 3)]
#[case::phrase(json!({"match_phrase": {"t": "a b c"}}), 1)]
#[case::match_on_a_number(json!({"match": {"n": 1}}), 2)]
#[case::best_field(json!({"multi_match": {"query": "a b", "fields": ["t", "u", "k"]}}), 5)]
#[case::summed_fields(json!({"multi_match": {"query": "a b", "fields": ["t", "u"], "type": "most_fields"}}), 4)]
#[case::query_string(json!({"query_string": {"query": "k:a AND (b OR c)", "default_field": "t"}}), 3)]
#[case::query_string_on_a_keyword_too(json!({"query_string": {"query": "a b c", "fields": ["t", "k"]}}), 3)]
#[case::simple_query_string(json!({"simple_query_string": {"query": "a b", "fields": ["t", "k"]}}), 4)]
#[case::a_word_no_number_is(
    json!({"multi_match": {"query": "a", "fields": ["t", "n"], "lenient": true}}), 1
)]
#[case::constant_score(json!({"constant_score": {"filter": {"match": {"t": "a b"}}}}), 2)]
fn a_query_counts_its_leaves(index: Index, #[case] query: Value, #[case] expected: usize) {
    assert_eq!(count(&index, &query), expected);
}

#[rstest]
#[case::every_kind(json!({"must": [k("a")], "should": [k("b")], "filter": [k("c")], "must_not": [k("d")]}), 4)]
#[case::equal_clauses(json!({"should": [k("a"), k("a"), {"term": {"k": {"value": "a", "boost": 2}}}]}), 1)]
#[case::equal_clauses_that_are_counted(
    json!({"should": [k("a"), k("a"), k("b")], "minimum_should_match": 2}), 3
)]
#[case::equal_words_of_two_clauses(json!({"should": [{"match": {"t": "a b"}}, {"match": {"t": "b c"}}]}), 3)]
#[case::only_exclusions(json!({"must_not": [k("a"), k("b")]}), 3)]
#[case::exclusions_beside_a_filter(json!({"filter": [k("c"), {"bool": {"must_not": [k("a"), k("b")]}}]}), 3)]
#[case::a_requirement_nothing_meets(json!({"must": [k("a"), {"term": {"x": 1}}], "should": [k("b")]}), 0)]
#[case::an_alternative_nothing_meets(json!({"should": [k("a"), {"term": {"x": 1}}]}), 1)]
#[case::more_required_than_there_are(json!({"should": [k("a")], "minimum_should_match": 2}), 0)]
#[case::a_score_nobody_sees(
    json!({"filter": [{"bool": {"must": [k("a")], "should": [k("b"), k("c")]}}, k("d")]}), 2
)]
fn a_bool_counts_what_lucene_leaves_of_it(
    index: Index,
    #[case] body: Value,
    #[case] expected: usize,
) {
    assert_eq!(count(&index, &json!({"bool": body})), expected);
}

/// Each term a fuzzy word finds is a clause, also one that another word finds: Lucene gives it another boost there.
#[rstest]
#[case::one_word(json!({"match": {"t": {"query": "fix", "fuzziness": 1}}}), 3)]
#[case::best_two(json!({"match": {"t": {"query": "fix", "fuzziness": 1, "max_expansions": 2}}}), 2)]
#[case::same_terms(json!({"match": {"t": {"query": "fix fux", "fuzziness": 1}}}), 6)]
#[case::same_word(json!({"match": {"t": {"query": "fix fix", "fuzziness": 1}}}), 3)]
#[case::start_of_the_last(json!({"match_bool_prefix": {"t": {"query": "fix f", "fuzziness": 1}}}), 4)]
#[case::whole_words(json!({"match_bool_prefix": {"t": "fix f"}}), 2)]
#[case::constant(json!({"fuzzy": {"t": {"value": "fix", "rewrite": "constant_score"}}}), 1)]
#[case::nothing_near(json!({"match": {"t": {"query": "zebra", "fuzziness": 1}}}), 0)]
fn a_fuzzy_word_counts_the_terms_it_finds(
    index: Index,
    #[case] query: Value,
    #[case] expected: usize,
) {
    let (_, shard) = index.engine.index_for("a", "0").unwrap();
    let source = json!({"t": "fax fix fox dog"}).to_string();
    shard.write("0", |_| Ok(Change::Index(source))).unwrap();
    index.engine.refresh("a").unwrap();
    assert_eq!(count(&index, &query), expected);
}
