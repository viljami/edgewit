//! The whole answer to a search past `indices.query.bool.max_clause_count` (1024) or `search.max_buckets` (65,535), as
//! OpenSearch 3.10.1 gives it: what it counts, and the error around the limit's own. Both limits keep their defaults,
//! because they are the cluster's and other tests search at the same time.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/search-settings/>

use std::fmt::Write as _;

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
};

/// How many documents the index has, `n` and the keyword `k` their number.
const DOCS: usize = 257;

/// An index of [`DOCS`] documents, one of them far from the others in `far`.
async fn index() -> String {
    let name = unique_name("limits-envelope");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {
            "k": {"type": "keyword"}, "t": {"type": "text"}, "n": {"type": "long"}, "far": {"type": "long"},
            "d": {"type": "date"},
        }},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let mut lines = String::new();
    for n in 0..DOCS {
        let far = if n == 0 { 1_000_000 } else { 0 };
        writeln!(
            lines,
            "{{\"index\":{{}}}}\n{{\"n\":{n},\"k\":\"k{n}\",\"t\":\"a\",\"d\":0,\"far\":{far}}}"
        )
        .unwrap();
    }
    let answer = ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&lines)).await;
    assert_eq!(answer["errors"], false);
    name
}

/// `count` clauses, each made by `clause` from its number, dealt over four `bool`s in their `inner` list, which are
/// the `outer` list of one `bool`.
fn nested(count: usize, outer: &str, inner: &str, clause: fn(usize) -> Value) -> Value {
    let groups: Vec<Value> = (0..4)
        .map(|group| {
            let clauses: Vec<Value> = (group..count).step_by(4).map(clause).collect();
            json!({"bool": {inner: clauses}})
        })
        .collect();
    json!({"bool": {outer: groups}})
}

fn term(n: usize) -> Value {
    json!({"term": {"k": format!("x{n}")}})
}

fn same_term(_: usize) -> Value {
    json!({"term": {"k": "x"}})
}

fn two_words(n: usize) -> Value {
    json!({"match": {"t": format!("x{n} y{n}")}})
}

fn both_words(n: usize) -> Value {
    json!({"match": {"t": {"query": format!("x{n} y{n}"), "operator": "and"}}})
}

fn phrase(n: usize) -> Value {
    json!({"match_phrase": {"t": format!("x{n} y{n}")}})
}

fn best_field(n: usize) -> Value {
    json!({"multi_match": {"query": format!("x{n} y{n}"), "fields": ["t", "k"]}})
}

fn range(n: usize) -> Value {
    json!({"range": {"far": {"gte": n, "lte": n + 10}}})
}

fn prefix(n: usize) -> Value {
    json!({"prefix": {"k": format!("x{n}")}})
}

fn unmapped(n: usize) -> Value {
    json!({"term": {"nowhere": n}})
}

/// OpenSearch's refusal of a search on the shard of `index` for `cause`, which is not one of its own exceptions.
fn too_many_clauses(index: &str, kind: &str, reason: &str) -> Value {
    let cause = json!({"type": kind, "reason": reason});
    let mut twice = cause.clone();
    twice["caused_by"] = cause.clone();
    json!({
        "error": {
            "root_cause": [cause], "type": "search_phase_execution_exception", "reason": "all shards failed",
            "phase": "query", "grouped": true,
            "failed_shards": [{"shard": 0, "index": index, "reason": cause}],
            "caused_by": twice,
        },
        "status": 400,
    })
}

const BOOL: (&str, &str) = ("too_many_clauses", "maxClauseCount is set to 1024");
const TREE: (&str, &str) = (
    "too_many_nested_clauses",
    "Query contains too many nested clauses; maxClauseCount is set to 1024",
);

/// The answer without the id of the node that failed, which is each node's own.
fn without_node(mut answer: Value) -> Value {
    for shard in answer["error"]["failed_shards"]
        .as_array_mut()
        .into_iter()
        .flatten()
    {
        let node = shard.as_object_mut().unwrap().remove("node");
        assert!(node.is_some_and(|node| node.is_string()), "{shard}");
    }
    answer
}

#[rstest]
#[case::alternatives("should", "should", term, 1024, BOOL)]
#[case::requirements("filter", "filter", term, 1024, BOOL)]
#[case::required_alternatives("filter", "should", term, 1025, TREE)]
#[case::must_alternatives("must", "should", term, 1025, TREE)]
#[case::exclusions("must_not", "should", term, 1024, TREE)]
#[case::words("should", "should", two_words, 512, BOOL)]
#[case::required_words("filter", "filter", both_words, 512, BOOL)]
#[case::required_word_groups("should", "should", both_words, 512, TREE)]
#[case::phrases("should", "should", phrase, 1024, BOOL)]
#[case::fields("should", "should", best_field, 341, TREE)]
#[case::numbers("should", "should", range, 512, TREE)]
#[case::patterns("should", "should", prefix, 1024, BOOL)]
#[tokio::test]
async fn the_clauses_of_nested_bools_count_together(
    #[case] outer: &str,
    #[case] inner: &str,
    #[case] clause: fn(usize) -> Value,
    #[case] most: usize,
    #[case] (kind, reason): (&str, &str),
) {
    let name = index().await;
    let body = |count| json!({"query": nested(count, outer, inner, clause)}).to_string();
    let search = format!("/{name}/_search");

    let (fits, answer) = call("POST", &search, Some(&body(most))).await;
    let (_, refused) = call("POST", &search, Some(&body(most + 1))).await;
    let (_, count) = call("POST", &format!("/{name}/_count"), Some(&body(most + 1))).await;

    delete_index_quietly(&name).await;
    assert_eq!(fits, StatusCode::OK, "{answer}");
    let expected = too_many_clauses(&name, kind, reason);
    assert_eq!(without_node(refused), expected);
    assert_eq!(without_node(count), expected);
}

#[rstest]
#[case::the_same_clause(same_term)]
#[case::a_field_no_document_has(unmapped)]
#[tokio::test]
async fn clauses_that_change_nothing_do_not_count(#[case] clause: fn(usize) -> Value) {
    let name = index().await;
    let body = json!({"query": nested(3000, "should", "should", clause)}).to_string();
    let (status, answer) = call("POST", &format!("/{name}/_search"), Some(&body)).await;
    delete_index_quietly(&name).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
}

/// `count` ranges of `n`, no two of them the same.
fn ranges(count: usize) -> Value {
    let ranges: Vec<Value> = (0..count).map(|n| json!({"from": 100_000 + n})).collect();
    json!({"range": {"field": "n", "ranges": ranges}})
}

fn within(mut outer: Value, inner: &Value) -> Value {
    outer["aggs"] = json!({"inner": inner});
    outer
}

fn filters(count: usize) -> Value {
    json!({"filters": {"filters": vec![json!({"match_all": {}}); count]}})
}

/// Buckets of 1 from the documents' 0 (or their one date) to `count - 1`, most of them empty.
fn histogram(count: usize) -> Value {
    json!({"histogram": {
        "field": "n", "interval": 1, "extended_bounds": {"min": 0, "max": count - 1}
    }})
}

fn date_histogram(count: usize) -> Value {
    json!({"date_histogram": {
        "field": "d", "fixed_interval": "1ms", "extended_bounds": {"min": 0, "max": count - 1}
    }})
}

fn reason(count: usize) -> Value {
    json!({
        "type": "too_many_buckets_exception",
        "reason": format!(
            "Trying to create too many buckets. Must be less than or equal to: [65535] but was [{count}]. This limit \
             can be set by changing the [search.max_buckets] cluster level setting."
        ),
        "max_buckets": 65_535,
    })
}

/// `counted`: what OpenSearch had counted when it stopped.
#[rstest]
#[case::ranges(within(ranges(250), &ranges(250)), within(ranges(257), &ranges(256)), 65_537)]
#[case::filters(within(filters(250), &ranges(250)), within(filters(257), &ranges(256)), 65_537)]
#[case::terms(
    within(json!({"terms": {"field": "k", "size": 257}}), &ranges(250)),
    within(json!({"terms": {"field": "k", "size": 257}}), &ranges(256)),
    65_536
)]
#[case::histogram(histogram(65_535), histogram(65_536), 65_536)]
#[case::date_histogram(date_histogram(65_535), date_histogram(65_536), 65_536)]
#[tokio::test]
async fn the_buckets_of_every_level_count_together(
    #[case] fits: Value,
    #[case] too_many: Value,
    #[case] counted: usize,
) {
    let name = index().await;
    let search = format!("/{name}/_search?filter_path=error,status,timed_out");
    let body = |agg: Value| json!({"size": 0, "aggs": {"outer": agg}}).to_string();

    let (accepted, answer) = call("POST", &search, Some(&body(fits))).await;
    let (_, refused) = call("POST", &search, Some(&body(too_many))).await;

    delete_index_quietly(&name).await;
    assert_eq!(accepted, StatusCode::OK, "{answer}");
    assert_eq!(
        refused,
        json!({
            "error": {
                "root_cause": [], "type": "search_phase_execution_exception", "reason": "", "phase": "fetch",
                "grouped": true, "failed_shards": [], "caused_by": reason(counted),
            },
            "status": 503,
        })
    );
}

/// A page is refused for the size it asks for, before anything is read.
#[tokio::test]
async fn a_composite_page_may_not_ask_for_more_than_the_limit() {
    let name = index().await;
    let search = format!("/{name}/_search");
    let body = |size: usize| {
        let sources = json!([{"k": {"terms": {"field": "k"}}}]);
        json!({"size": 0, "aggs": {"c": {"composite": {"size": size, "sources": sources}}}})
            .to_string()
    };

    let (accepted, _) = call("POST", &search, Some(&body(65_535))).await;
    let (_, refused) = call("POST", &search, Some(&body(65_536))).await;

    delete_index_quietly(&name).await;
    assert_eq!(accepted, StatusCode::OK);
    let cause = reason(65_536);
    assert_eq!(
        without_node(refused),
        json!({
            "error": {
                "root_cause": [cause], "type": "search_phase_execution_exception", "reason": "all shards failed",
                "phase": "query", "grouped": true,
                "failed_shards": [{"shard": 0, "index": name, "reason": cause}],
                "caused_by": cause,
            },
            "status": 503,
        })
    );
}
