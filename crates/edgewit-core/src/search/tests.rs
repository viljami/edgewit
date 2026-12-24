use std::{path::Path, sync::Arc};

use rstest::{fixture, rstest};
use serde_json::{Value, json};
use tempfile::TempDir;

mod aliases;
mod annotated;
mod bools;
mod collapsed;
mod constants;
mod decimals;
mod features;
mod joined;
mod keyword_columns;
mod nanos;
mod narrowing;
mod new_types;
mod objects;
mod pages;
mod percolator;
mod range_fields;
mod shapes;
mod sorting;
mod stop_words;
mod stopping;
mod typed;
mod unsigned;
mod word_parameters;
mod words_and_values;

use super::*;
use crate::{
    catalog::Catalog, engine::Engine, error::ErrorKind, json_tree, mapping::Mappings,
    search::request, shard::Change,
};

const MEMORY: usize = 15 << 20;

/// An engine with index `items` holding five documents, two of them without `n`.
struct Items {
    dir: TempDir,
    engine: Engine,
}

impl Items {
    fn targets(&self) -> Vec<Target> {
        self.engine.targets("items").unwrap()
    }

    fn search(&self, body: &Value) -> Result<SearchResult, IndexError> {
        let node = json_tree::parse(&body.to_string()).unwrap();
        let request = request::search(Some(&node), None, None)?;
        search(&self.targets(), &request)
    }

    fn ids(&self, body: &Value) -> Vec<String> {
        self.search(body)
            .unwrap()
            .hits
            .iter()
            .map(|hit| hit["_id"].as_str().unwrap().to_owned())
            .collect()
    }

    fn put(&self, id: &str, source: &Value) {
        let (_, shard) = self.engine.index_for("items", id).unwrap();
        let source = source.to_string();
        shard.write(id, |_| Ok(Change::Index(source))).unwrap();
    }
}

fn open(dir: &Path) -> Engine {
    let engine = Engine::new(Arc::new(Catalog::open(dir).unwrap()), dir, MEMORY);
    engine.recover().unwrap();
    engine
}

#[fixture]
fn items() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({
        "dynamic": "strict",
        "properties": {
            "k": {"type": "keyword"},
            "n": {"type": "long"},
            "at": {"type": "date"},
            "flag": {"type": "boolean"},
            "t": {"type": "text"}
        }
    }))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    for (id, source) in [
        (
            "1",
            json!({"k": "a", "n": 3, "at": "2024-01-01", "flag": true, "t": "The quick fox"}),
        ),
        (
            "2",
            json!({"k": "b", "n": 1, "at": "2024-02-01", "flag": false, "t": "fox, fox and dog"}),
        ),
        (
            "3",
            json!({"k": "c", "n": [2, 9], "at": "2024-03-01", "t": ""}),
        ),
        ("4", json!({"k": "a"})),
        ("5", json!({"flag": true, "t": "QUICK"})),
    ] {
        items.put(id, &source);
    }
    items.engine.refresh("items").unwrap();
    items
}

#[rstest]
#[case::keyword(json!({"term": {"k": "a"}}), &["1", "4"])]
#[case::number(json!({"term": {"n": 9}}), &["3"])]
#[case::number_as_text(json!({"term": {"n": "9"}}), &["3"])]
#[case::numbers(json!({"terms": {"n": [1, 9, 100]}}), &["2", "3"])]
#[case::number_filter(json!({"bool": {"must": [{"term": {"k": "a"}}], "filter": [{"term": {"n": 3}}]}}), &["1"])]
#[case::fractional_number(json!({"term": {"n": 2.5}}), &[])]
#[case::range(json!({"range": {"n": {"gte": 2, "lt": 9}}}), &["1", "3"])]
#[case::date_range(json!({"range": {"at": {"gt": "2024-01-15"}}}), &["2", "3"])]
#[case::below_every_value(json!({"range": {"n": {"lt": -100}}}), &[])]
#[case::above_every_value(json!({"range": {"at": {"gte": "2100-01-01"}}}), &[])]
#[case::open_below(json!({"range": {"at": {"lt": "2024-02-01"}}}), &["1"])]
#[case::exists(json!({"exists": {"field": "n"}}), &["1", "2", "3"])]
#[case::ids(json!({"ids": {"values": ["5", "2", "nope"]}}), &["2", "5"])]
#[case::must_not(json!({"bool": {"must_not": {"exists": {"field": "k"}}}}), &["5"])]
fn queries_find_matching_documents(items: Items, #[case] query: Value, #[case] expected: &[&str]) {
    let mut ids = items.ids(&json!({"query": query}));
    ids.sort();
    assert_eq!(ids, expected);
}

#[rstest]
fn sort_puts_missing_values_last_both_ways(items: Items) {
    let ascending = items.ids(&json!({"sort": [{"n": "asc"}, "_doc"]}));
    let descending = items.ids(&json!({"sort": [{"n": "desc"}, "_doc"]}));
    // Multi-valued `3` sorts by its minimum ascending and its maximum descending.
    assert_eq!(ascending, ["2", "3", "1", "4", "5"]);
    assert_eq!(descending, ["3", "1", "2", "4", "5"]);
}

#[rstest]
fn search_after_continues_where_a_page_ended(items: Items) {
    let first = items
        .search(&json!({"size": 2, "sort": [{"k": "asc"}, "_doc"]}))
        .unwrap();
    let last = first.hits.last().unwrap()["sort"].clone();
    let next = items.ids(&json!({"size": 2, "sort": [{"k": "asc"}, "_doc"], "search_after": last}));
    assert_eq!(next, ["2", "3"]);
}

#[rstest]
fn track_total_hits_caps_the_count(items: Items) {
    let capped = items.search(&json!({"track_total_hits": 2})).unwrap();
    let untracked = items.search(&json!({"track_total_hits": false})).unwrap();
    assert_eq!(capped.total, Some((2, false)));
    assert_eq!(untracked.total, None);
}

/// A constant-score query sorted by score, or a `_doc` sort, stops once its hits and its count are settled; the
/// hits and the total are those of a full collection.
#[rstest]
#[case::match_all(json!({"size": 1, "track_total_hits": 2}), &["1"], Some((2, false)))]
#[case::untracked(json!({"size": 2, "track_total_hits": false, "sort": ["_doc"]}), &["1", "2"], None)]
#[case::doc_descending(json!({"size": 1, "track_total_hits": 2, "sort": [{"_doc": "desc"}]}), &["5"], Some((2, false)))]
#[case::exact_below_the_cap(json!({"size": 1, "track_total_hits": 5, "query": {"range": {"n": {"gte": 1}}}}), &["1"], Some((3, true)))]
#[case::exists_on_text(json!({"size": 1, "track_total_hits": 3, "query": {"exists": {"field": "t"}}}), &["1"], Some((3, true)))]
fn collection_stops_early_without_changing_the_answer(
    items: Items,
    #[case] body: Value,
    #[case] expected: &[&str],
    #[case] total: Option<(u64, bool)>,
) {
    assert_eq!(items.ids(&body), expected);
    assert_eq!(items.search(&body).unwrap().total, total);
}

#[rstest]
fn field_sort_leaves_hits_unscored(items: Items) {
    let result = items.search(&json!({"sort": [{"k": "asc"}]})).unwrap();
    assert_eq!(result.max_score, None);
    assert_eq!(result.hits[0]["_score"], Value::Null);
}

#[rstest]
fn only_refreshed_documents_are_found(items: Items) {
    items.put("6", &json!({"k": "a"}));
    let before = count(&items.targets(), &query::Query::MatchAll { boost: 1.0 }).unwrap();
    items.engine.refresh("items").unwrap();
    let after = count(&items.targets(), &query::Query::MatchAll { boost: 1.0 }).unwrap();
    assert_eq!((before, after), (5, 6));
}

#[rstest]
#[case::window(json!({"from": 9999, "size": 2}), "Result window is too large, from + size must be less than or equal to: [10000] but was [10001]. See the scroll api for a more efficient way to request large data sets. This limit can be set by changing the [index.max_result_window] index level setting.")]
#[case::unmapped_sort(json!({"sort": [{"nope": "asc"}]}), "No mapping found for [nope] in order to sort on")]
#[case::after_without_sort(json!({"search_after": [1]}), "Sort must contain at least one field.")]
#[case::bad_number(json!({"query": {"term": {"n": "abc"}}}), "failed to create query: For input string: \"abc\"")]
fn shard_failures_are_wrapped(items: Items, #[case] body: Value, #[case] reason: &str) {
    let error = items.search(&body).unwrap_err();
    assert_eq!(error.kind, ErrorKind::SearchPhaseExecutionException);
    let cause = error.detail.unwrap().cause.unwrap();
    assert_eq!(cause.reason, reason);
}

#[rstest]
fn a_reopened_index_answers_searches(items: Items) {
    let dir = items.dir;
    items.engine.commit_all().unwrap();
    drop(items.engine);
    let engine = open(dir.path());
    let targets = engine.targets("items").unwrap();
    let query = query::Query::MatchAll { boost: 1.0 };
    assert_eq!(count(&targets, &query).unwrap(), 5);
}

#[rstest]
#[case::any_term(json!({"match": {"t": "quick fox"}}), &["1", "2", "5"])]
#[case::every_term(json!({"match": {"t": {"query": "quick fox", "operator": "and"}}}), &["1"])]
#[case::minimum_should_match(json!({"match": {"t": {"query": "quick fox dog", "minimum_should_match": 2}}}), &["1", "2"])]
#[case::no_terms(json!({"match": {"t": "!!"}}), &[])]
#[case::no_terms_all(json!({"match": {"t": {"query": "!!", "zero_terms_query": "all"}}}), &["1", "2", "3", "4", "5"])]
#[case::term_is_one_token(json!({"term": {"t": "quick"}}), &["1", "5"])]
#[case::term_is_not_analyzed(json!({"term": {"t": "Quick"}}), &[])]
#[case::keyword_is_a_term(json!({"match": {"k": "a"}}), &["1", "4"])]
fn match_finds_analyzed_terms(items: Items, #[case] query: Value, #[case] expected: &[&str]) {
    let mut ids = items.ids(&json!({"query": query}));
    ids.sort();
    assert_eq!(ids, expected);
}

#[rstest]
fn match_ranks_frequent_terms_in_short_values_first(items: Items) {
    assert_eq!(
        items.ids(&json!({"query": {"match": {"t": "fox"}}})),
        ["2", "1"]
    );
    assert_eq!(
        items.ids(&json!({"query": {"match": {"t": "quick"}}})),
        ["5", "1"]
    );
}

/// Lucene counts `exists` from term statistics, which leave out the `""` of document 3 that the query returns.
#[rstest]
fn exists_on_text_counts_values_with_tokens(items: Items) {
    let result = items
        .search(&json!({"query": {"exists": {"field": "t"}}}))
        .unwrap();
    assert_eq!(result.hits.len(), 4);
    assert_eq!(result.total, Some((3, true)));
    let body = json_tree::parse(r#"{"query": {"exists": {"field": "t"}}}"#).unwrap();
    let query = request::count(Some(&body)).unwrap();
    assert_eq!(count(&items.targets(), &query).unwrap(), 3);
}

#[rstest]
#[case::best_fields(json!({"multi_match": {"query": "quick", "fields": ["t", "k"]}}), &["1", "5"])]
#[case::pattern(json!({"multi_match": {"query": "a", "fields": ["*"]}}), &["1", "4"])]
#[case::most_fields(json!({"multi_match": {"query": "a", "fields": ["t", "k"], "type": "most_fields"}}), &["1", "4"])]
#[case::phrase(json!({"multi_match": {"query": "quick fox", "fields": ["t"], "type": "phrase"}}), &["1"])]
#[case::more_required_than_terms(json!({"match": {"t": {"query": "quick fox", "minimum_should_match": 3}}}), &[])]
#[case::and_with_minimum(json!({"match": {"t": {"query": "quick fox", "operator": "and", "minimum_should_match": 1}}}), &[])]
#[case::one_term_ignores_minimum(json!({"match": {"t": {"query": "fox", "minimum_should_match": 3}}}), &["1", "2"])]
fn multi_match_and_minimums_find_documents(
    items: Items,
    #[case] query: Value,
    #[case] expected: &[&str],
) {
    let mut ids = items.ids(&json!({"query": query}));
    ids.sort();
    assert_eq!(ids, expected);
}

/// A field that matches nothing in the segment (a keyword the text never equals) leaves the hits, their order and
/// their scores those of the other field alone.
#[rstest]
fn best_fields_with_one_field_matching_scores_as_that_field(items: Items) {
    let hits = |query: Value| {
        items
            .search(&json!({"query": query, "size": 2}))
            .unwrap()
            .hits
            .iter()
            .map(|hit| (hit["_id"].clone(), hit["_score"].clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        hits(json!({"multi_match": {"query": "quick fox", "fields": ["t", "k"]}})),
        hits(json!({"match": {"t": "quick fox"}}))
    );
}

#[rstest]
fn best_fields_scores_the_best_field(items: Items) {
    let score = |query: Value| {
        items.search(&json!({"query": query})).unwrap().hits[0]["_score"]
            .as_f64()
            .unwrap()
    };
    let text = score(json!({"match": {"t": "quick"}}));
    let both = score(json!({"multi_match": {"query": "quick", "fields": ["t", "t.nope"]}}));
    assert!((text - both).abs() < 1e-9);
}

#[rstest]
#[case::text_prefix(json!({"prefix": {"t": "qu"}}), &["1", "5"])]
#[case::text_tokens_are_lowercase(json!({"prefix": {"t": "QU"}}), &[])]
#[case::keyword_prefix(json!({"prefix": {"k": "a"}}), &["1", "4"])]
#[case::wildcard(json!({"wildcard": {"t": "f?x"}}), &["1", "2"])]
#[case::wildcard_any_case(json!({"wildcard": {"k": {"value": "A*", "case_insensitive": true}}}), &["1", "4"])]
#[case::unmapped(json!({"prefix": {"nope": "a"}}), &[])]
#[case::regexp(json!({"regexp": {"t": "f.x"}}), &["1", "2"])]
#[case::regexp_any_case(json!({"regexp": {"k": {"value": "A.*", "case_insensitive": true}}}), &["1", "4"])]
#[case::boolean_any_case(json!({"term": {"flag": {"value": "true", "case_insensitive": true}}}), &["1", "5"])]
#[case::regexp_in_query_string(json!({"query_string": {"query": "t:/F[aeiou]x/"}}), &["1", "2"])]
fn term_patterns_find_terms(items: Items, #[case] query: Value, #[case] expected: &[&str]) {
    let mut ids = items.ids(&json!({"query": query}));
    ids.sort();
    assert_eq!(ids, expected);
}

#[rstest]
#[case::number(json!({"wildcard": {"n": "3*"}}), "wildcard", "[n] which is of type [long]")]
#[case::boolean(json!({"prefix": {"flag": "tr"}}), "prefix", "[flag] which is of type [boolean]")]
fn term_patterns_refuse_other_field_types(
    items: Items,
    #[case] query: Value,
    #[case] kind: &str,
    #[case] field: &str,
) {
    let err = items.search(&json!({"query": query})).unwrap_err();
    let cause = err
        .detail
        .and_then(|detail| detail.cause)
        .expect("shard failure");
    assert_eq!(
        cause.reason,
        format!("Can only use {kind} queries on keyword and text fields - not on {field}")
    );
}

/// `count` words, `w0 w1 ...`.
fn words(count: usize) -> String {
    let words: Vec<String> = (0..count).map(|n| format!("w{n}")).collect();
    words.join(" ")
}

/// One `bool` holds 1024 clauses, a word of a `match` or a query string being one; one more is refused.
#[rstest]
#[case::match_words(|n| json!({"match": {"t": words(n)}}), "failed to create query: maxClauseCount is set to 1024")]
#[case::match_every_word(
    |n| json!({"match": {"t": {"query": words(n), "operator": "and"}}}),
    "failed to create query: maxClauseCount is set to 1024"
)]
#[case::should(
    |n| json!({"bool": {"should": vec![json!({"term": {"k": "a"}}); n]}}),
    "failed to create query: maxClauseCount is set to 1024"
)]
#[case::all_kinds_of_clause(
    |n| json!({"bool": {
        "must": [{"term": {"k": "a"}}], "must_not": [{"term": {"k": "b"}}],
        "filter": vec![json!({"term": {"k": "a"}}); n - 2],
    }}),
    "failed to create query: maxClauseCount is set to 1024"
)]
#[case::simple_query_string(
    |n| json!({"simple_query_string": {"query": words(n), "fields": ["t"]}}),
    "failed to create query: maxClauseCount is set to 1024"
)]
#[case::query_string(|n| json!({"query_string": {"query": words(n)}}), "Failed to parse query [w0 w1 ")]
#[case::query_string_group(
    |n| json!({"query_string": {"query": format!("k:a AND ({})", words(n))}}),
    "Failed to parse query [k:a AND (w0 w1 "
)]
fn a_bool_holds_1024_clauses(
    items: Items,
    #[case] query: fn(usize) -> Value,
    #[case] refused: &str,
) {
    items.search(&json!({"query": query(1024)})).unwrap();

    let err = items.search(&json!({"query": query(1025)})).unwrap_err();

    let cause = err.detail.and_then(|detail| detail.cause).unwrap();
    assert!(cause.reason.starts_with(refused), "{}", cause.reason);
}

#[rstest]
fn terms_holds_65536_values(items: Items) {
    let terms = |count: usize| {
        let values: Vec<String> = (0..count).map(|n| format!("v{n}")).collect();
        items.search(&json!({"query": {"terms": {"k": values}}}))
    };
    terms(65_536).unwrap();

    let err = terms(65_537).unwrap_err();

    let cause = err.detail.and_then(|detail| detail.cause).unwrap();
    assert_eq!(
        cause.reason,
        "failed to create query: The number of terms [65537] used in the Terms Query request has exceeded the allowed \
         maximum of [65536]. This maximum can be set by changing the [index.max_terms_count] index level setting."
    );
}

/// With every field as the default, a field that cannot hold the text matches nothing; otherwise the query fails.
#[rstest]
#[case::word_on_a_number(json!({"query": "n:abc"}), Some(&[][..]))]
#[case::pattern_on_a_number(json!({"query": "n:ab*"}), Some(&[][..]))]
#[case::range_on_a_number(json!({"query": "n:[a TO b]"}), Some(&[][..]))]
#[case::bad_regex(json!({"query": "t:/[a/"}), Some(&[][..]))]
#[case::other_clauses_still_match(json!({"query": "n:abc OR t:dog"}), Some(&["2"][..]))]
#[case::star_among_the_fields(json!({"query": "n:abc", "fields": ["t", "*"]}), Some(&[][..]))]
#[case::pattern_over_every_field(json!({"query": "fo*"}), Some(&["1", "2"][..]))]
#[case::strict_word(json!({"query": "n:abc", "lenient": false}), None)]
#[case::strict_pattern(json!({"query": "n:ab*", "lenient": false}), None)]
#[case::strict_range(json!({"query": "n:[a TO b]", "lenient": false}), None)]
#[case::strict_pattern_over_every_field(json!({"query": "fo*", "lenient": false}), None)]
#[case::listed_fields_are_strict(json!({"query": "n:abc", "fields": ["t"]}), None)]
#[case::lenient_listed_fields(json!({"query": "fo*", "fields": ["t", "n"], "lenient": true}), Some(&["1", "2"][..]))]
fn query_string_is_lenient_over_every_field(
    items: Items,
    #[case] options: Value,
    #[case] expected: Option<&[&str]>,
) {
    let answer = items.search(&json!({"query": {"query_string": options}}));
    match expected {
        None => {
            let refused = answer.map(|found| found.hits).unwrap_err();
            let cause = refused.detail.unwrap().cause.unwrap();
            assert_eq!(cause.kind, ErrorKind::QueryShardException, "{cause:?}");
        }
        Some(expected) => {
            let mut ids: Vec<String> = answer
                .unwrap()
                .hits
                .iter()
                .map(|hit| hit["_id"].as_str().unwrap().to_owned())
                .collect();
            ids.sort();
            assert_eq!(ids, expected);
        }
    }
}

/// A pattern or a range on several fields scores its best field, plus `tie_breaker` times the others;
/// `simple_query_string` sums them.
#[rstest]
#[case::wildcard("query_string", json!({"query": "wol*"}), 1.0)]
#[case::regex("query_string", json!({"query": "/wol.*/"}), 1.0)]
#[case::tie_breaker("query_string", json!({"query": "wol*", "fields": ["t", "k"], "tie_breaker": 0.5}), 1.5)]
#[case::field_boosts("query_string", json!({"query": "wol*", "fields": ["t^3", "k"]}), 3.0)]
#[case::range("query_string", json!({"query": "[7 TO 7]", "fields": ["n^2", "k"]}), 2.0)]
#[case::simple("simple_query_string", json!({"query": "wol*", "fields": ["t", "k"]}), 2.0)]
fn query_string_scores_the_best_field(
    items: Items,
    #[case] name: &str,
    #[case] options: Value,
    #[case] expected: f64,
) {
    items.put("6", &json!({"k": "wolf", "t": "wolf", "n": 7}));
    items.engine.refresh("items").unwrap();

    let found = items.search(&json!({"query": {name: options}})).unwrap();

    let scores: Vec<f64> = found
        .hits
        .iter()
        .map(|hit| hit["_score"].as_f64().unwrap())
        .collect();
    assert_eq!(scores.len(), 1, "{:?}", found.hits);
    assert!((scores[0] - expected).abs() < 1e-6, "{scores:?}");
}

/// Lucene's doc ids follow the order segments were written in, and `_doc` and full ties sort by them: so documents of
/// later refreshes come after earlier ones, whatever order tantivy lists the segments in (#134).
#[rstest]
fn doc_order_follows_the_order_segments_were_written(items: Items) {
    for id in 6..=10 {
        items.put(&id.to_string(), &json!({"k": "z"}));
        items.engine.refresh("items").unwrap();
    }
    let segments = items.targets()[0].1.searcher().segment_readers().len();

    let by_doc = items.ids(&json!({"size": 10, "sort": ["_doc"]}));
    let ties =
        items.ids(&json!({"size": 5, "query": {"term": {"k": "z"}}, "sort": [{"k": "asc"}]}));

    assert!(segments > 1, "{segments} segments");
    assert_eq!(by_doc, ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10"]);
    assert_eq!(ties, ["6", "7", "8", "9", "10"]);
}
