//! What OpenSearch 3.10.1 refuses with `search.allow_expensive_queries: false`, recorded from it.

use std::sync::Arc;

use rstest::{fixture, rstest};
use serde_json::{Value, json};
use tantivy::collector::Count;

use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    error::IndexError,
    json_tree,
    mapping::Mappings,
    search::{
        compile::{self, Context},
        query,
    },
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
        "k": {"type": "keyword"}, "t": {"type": "text"}, "n": {"type": "long"}, "w": {"type": "wildcard"},
        "c": {"type": "constant_keyword", "value": "x"}, "f": {"type": "flat_object"},
        "starts": {"type": "text", "index_prefixes": {}}, "s": {"type": "search_as_you_type"},
        "off": {"type": "keyword", "index": false}, "o": {"type": "nested", "properties": {"k": {"type": "keyword"}}},
        "j": {"type": "join", "relations": {"p": "q"}}, "saved": {"type": "percolator"},
        "v": {"type": "knn_vector", "dimension": 2},
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    Index { _dir: dir, engine }
}

/// How many documents `body` finds.
fn run(index: &Index, body: &Value, allows_expensive: bool) -> Result<usize, IndexError> {
    let (meta, shard) = index.engine.index_for("a", "0").unwrap();
    let searcher = shard.searcher();
    let ctx = Context {
        allows_expensive,
        ..Context::of((&meta, &shard), &searcher, 0)
    };
    let query = query::parse(&json_tree::parse(&body.to_string()).unwrap()).unwrap();
    let compiled = compile::compile(&query, &ctx)?;
    Ok(searcher.search(&compiled, &Count).unwrap())
}

const PREFIX: &str = "[prefix] queries";
const WILDCARD: &str = "[wildcard] queries";
const REGEXP: &str = "[regexp] queries";
const FUZZY: &str = "[fuzzy] queries";
const RANGE: &str = "[range] queries on [text] or [keyword] fields";
const JOINING: &str = "[joining] queries";

#[rstest]
#[case::prefix(json!({"prefix": {"k": "a"}}), PREFIX)]
#[case::prefix_of_text(json!({"prefix": {"t": "a"}}), PREFIX)]
#[case::prefix_too_long_for_the_index(json!({"prefix": {"starts": "abcdefgh"}}), PREFIX)]
#[case::prefix_in_an_object(json!({"prefix": {"f.a": "a"}}), PREFIX)]
#[case::last_word(json!({"match_bool_prefix": {"t": "a b"}}), PREFIX)]
#[case::wildcard(json!({"wildcard": {"k": "a*"}}), WILDCARD)]
#[case::wildcard_on_a_field_without_index(json!({"wildcard": {"off": "a*"}}), WILDCARD)]
#[case::regexp(json!({"regexp": {"t": "a.*"}}), REGEXP)]
#[case::fuzzy(json!({"fuzzy": {"k": "abc"}}), FUZZY)]
#[case::fuzzy_match(json!({"match": {"t": {"query": "abc", "fuzziness": 1}}}), FUZZY)]
#[case::range(json!({"range": {"k": {"gte": "a"}}}), RANGE)]
#[case::range_of_words(json!({"range": {"t": {"lt": "a"}}}), RANGE)]
#[case::range_on_a_field_without_index(json!({"range": {"off": {"lt": "a"}}}), RANGE)]
#[case::nested(json!({"nested": {"path": "o", "query": {"match_all": {}}}}), JOINING)]
#[case::nested_nowhere(json!({"nested": {"path": "x", "query": {"match_all": {}}, "ignore_unmapped": true}}), JOINING)]
#[case::has_child(json!({"has_child": {"type": "q", "query": {"match_all": {}}}}), JOINING)]
#[case::has_parent(json!({"has_parent": {"parent_type": "p", "query": {"match_all": {}}}}), JOINING)]
#[case::parent_id(json!({"parent_id": {"type": "q", "id": "1"}}), JOINING)]
#[case::percolate(json!({"percolate": {"field": "saved", "document": {"t": "a"}}}), "[percolate] queries")]
#[case::script(
    json!({"script_score": {"query": {"match_all": {}}, "script": {
        "lang": "knn", "source": "knn_score", "params": {"field": "v", "query_value": [1, 2], "space_type": "l2"}
    }}}),
    "[script score] queries"
)]
#[case::inside(json!({"bool": {"filter": {"wildcard": {"k": "a*"}}}}), WILDCARD)]
#[case::span_wildcard(json!({"span_multi": {"match": {"wildcard": {"t": "a*"}}}}), WILDCARD)]
#[case::span_fuzzy(json!({"span_multi": {"match": {"fuzzy": {"t": "abc"}}}}), FUZZY)]
#[case::span_range(json!({"span_multi": {"match": {"range": {"t": {"gte": "a"}}}}}), RANGE)]
#[case::query_string_prefix(json!({"query_string": {"query": "a*", "fields": ["t"]}}), PREFIX)]
#[case::query_string_wildcard(json!({"query_string": {"query": "a*b", "fields": ["t"]}}), WILDCARD)]
#[case::simple_query_string(json!({"simple_query_string": {"query": "a*", "fields": ["t"]}}), PREFIX)]
fn a_query_that_reads_many_words_or_joins_is_refused(
    index: Index,
    #[case] body: Value,
    #[case] what: &str,
) {
    assert!(run(&index, &body, true).is_ok(), "{body}");
    let hint = if what == PREFIX {
        " For optimised prefix queries on text fields please enable [index_prefixes]."
    } else {
        ""
    };
    let reason = format!(
        "{what} cannot be executed when 'search.allow_expensive_queries' is set to false.{hint}"
    );

    let error = run(&index, &body, false).unwrap_err();

    assert_eq!(error.reason, format!("failed to create query: {reason}"));
    let cause = error.detail.unwrap().caused_by.unwrap();
    assert_eq!((cause.kind.as_str(), cause.reason), ("exception", reason));
}

#[rstest]
#[case::word(json!({"term": {"k": "a"}}))]
#[case::word_in_any_case(json!({"term": {"k": {"value": "a", "case_insensitive": true}}}))]
#[case::phrase_prefix(json!({"match_phrase_prefix": {"t": "a b"}}))]
#[case::exists(json!({"exists": {"field": "k"}}))]
#[case::range_of_numbers(json!({"range": {"n": {"gte": 1}}}))]
#[case::range_without_an_end(json!({"range": {"k": {}}}))]
#[case::wildcard_field(json!({"wildcard": {"w": "a*"}}))]
#[case::regexp_on_a_wildcard_field(json!({"regexp": {"w": "a.*"}}))]
#[case::one_value(json!({"wildcard": {"c": "x*"}}))]
#[case::range_of_one_value(json!({"range": {"c": {"gte": "a"}}}))]
#[case::kept_start(json!({"prefix": {"starts": "abc"}}))]
#[case::kept_start_as_you_type(json!({"prefix": {"s": "abc"}}))]
#[case::no_such_field(json!({"wildcard": {"x": "a*"}}))]
#[case::span_prefix(json!({"span_multi": {"match": {"prefix": {"t": "a"}}}}))]
#[case::intervals(json!({"intervals": {"t": {"wildcard": {"pattern": "a*"}}}}))]
#[case::lenient_fuzzy(json!({"match": {"t": {"query": "abc", "fuzziness": 1, "lenient": true}}}))]
#[case::lenient_prefix(json!({"query_string": {"query": "t:a*"}}))]
fn other_queries_run(index: Index, #[case] body: Value) {
    run(&index, &body, false).unwrap();
}

#[rstest]
#[case::number(json!({"wildcard": {"n": "1*"}}), "Can only use wildcard queries on keyword and text fields - not on [n] which is of type [long]")]
#[case::fuzzy_number(json!({"fuzzy": {"n": "1"}}), "failed to create query: Can only use fuzzy queries on keyword and text fields - not on [n] which is of type [long]")]
#[case::long_regexp(
    json!({"regexp": {"k": "a".repeat(1001)}}),
    "failed to create query: The length of regex [1001] used in the Regexp Query request has exceeded the allowed maximum of [1000]. This maximum can be set by changing the [index.max_regex_length] index level setting."
)]
fn an_error_that_comes_first_stays(index: Index, #[case] body: Value, #[case] reason: &str) {
    assert_eq!(run(&index, &body, false).unwrap_err().reason, reason);
}

#[rstest]
#[case::start("t:a*")]
#[case::fuzzy("t:abc~")]
fn a_lenient_query_finds_nothing_for_the_refused_part(index: Index, #[case] text: &str) {
    let (_, shard) = index.engine.index_for("a", "0").unwrap();
    let source = json!({"t": "abc"}).to_string();
    shard.write("0", |_| Ok(Change::Index(source))).unwrap();
    index.engine.refresh("a").unwrap();
    let body = json!({"query_string": {"query": text}});

    assert_eq!(run(&index, &body, true).unwrap(), 1);
    assert_eq!(run(&index, &body, false).unwrap(), 0);
}
