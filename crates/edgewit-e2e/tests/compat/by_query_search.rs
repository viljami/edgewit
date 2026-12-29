//! What `_delete_by_query`, `_update_by_query` and `_reindex` take of their matches when the search says more than a
//! query, as OpenSearch 3.10.1 does it: with `sort`, `slice`, `min_score`, `post_filter` and `terminate_after`.

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{ok, refused},
    delete_by_query::index_with_documents,
    index::{delete_index_quietly, put_index, unique_name},
};

const SCROLLED: &str = "action_request_validation_exception";

/// The ids of the documents of `index`, in order.
async fn ids(index: &str) -> Vec<String> {
    let path = format!("/{index}/_search?_source=false&size=100");
    let found = ok("GET", &path, None).await;
    let hits = found["hits"]["hits"].as_array().unwrap();
    let ids = hits.iter().map(|hit| hit["_id"].as_str().unwrap().into());
    let mut ids: Vec<String> = ids.collect();
    ids.sort();
    ids
}

/// `body` with a query for every document.
fn every(body: &Value) -> String {
    let mut body = body.clone();
    body["query"] = json!({"match_all": {}});
    body.to_string()
}

#[rstest]
#[case::the_last("", json!({"sort": [{"x": "desc"}], "max_docs": 2}), &["1", "2", "3"])]
#[case::the_first("", json!({"sort": "x", "max_docs": 2}), &["3", "4", "5"])]
#[case::the_last_by_the_url("&sort=x:desc&max_docs=2", json!({}), &["1", "2", "3"])]
#[case::by_the_body_and_then_the_url("&sort=x:desc&max_docs=2", json!({"sort": "s"}), &["1", "4", "5"])]
#[case::in_batches_of_one("&scroll_size=1", json!({"sort": [{"x": "desc"}], "max_docs": 3}), &["1", "2"])]
#[case::all_in_an_order("", json!({"sort": [{"x": "desc"}]}), &[])]
#[case::until_two_are_found("&terminate_after=2", json!({}), &["3", "4", "5"])]
#[case::until_two_are_found_by_the_body("", json!({"terminate_after": 2}), &["3", "4", "5"])]
#[case::no_end("&terminate_after=0", json!({}), &[])]
#[case::filtered("", json!({"post_filter": {"term": {"s": "a"}}}), &["4", "5"])]
#[case::no_score_is_enough("", json!({"min_score": 2}), &["1", "2", "3", "4", "5"])]
#[case::a_slice("", json!({"slice": {"id": 0, "max": 2}}), &["1", "2"])]
#[case::a_long_timeout("&search_timeout=1m", json!({}), &[])]
#[case::no_timeout("&search_timeout=-1", json!({}), &[])]
#[tokio::test]
async fn a_delete_takes_what_its_search_means(
    #[case] parameters: &str,
    #[case] body: Value,
    #[case] left: &[&str],
) {
    let index = index_with_documents("by-query-search").await;

    let path = format!("/{index}/_delete_by_query?refresh=true{parameters}");
    let deleted = ok("POST", &path, Some(&every(&body))).await;

    let stayed = ids(&index).await;
    delete_index_quietly(&index).await;
    assert_eq!(stayed, left);
    assert_eq!(deleted["deleted"], 5 - left.len(), "{deleted}");
    assert_eq!(deleted["timed_out"], false, "{deleted}");
}

#[tokio::test]
async fn the_size_of_the_body_is_that_of_a_batch() {
    let index = index_with_documents("by-query-size").await;

    let path = format!("/{index}/_update_by_query");
    let by_two = ok("POST", &path, Some(r#"{"size":2}"#)).await;
    let path = format!("/{index}/_update_by_query?refresh=true&scroll_size=4&conflicts=proceed");
    let by_four = ok("POST", &path, Some(r#"{"size":2}"#)).await;

    delete_index_quietly(&index).await;
    assert_eq!(
        (&by_two["total"], &by_two["batches"]),
        (&json!(5), &json!(3))
    );
    assert_eq!(
        (&by_four["total"], &by_four["batches"]),
        (&json!(5), &json!(2))
    );
}

#[rstest]
#[case::the_last(json!({"sort": [{"x": "desc"}]}), &["4", "5"])]
#[case::the_first(json!({"sort": "x"}), &["1", "2"])]
#[case::filtered(json!({"post_filter": {"term": {"x": 3}}}), &["3"])]
#[case::until_one_is_found(json!({"terminate_after": 1}), &["1"])]
#[case::no_score_is_enough(json!({"min_score": 2}), &[])]
#[case::what_shapes_only_an_answer(json!({"sort": "x", "version": true, "explain": true}), &["1", "2"])]
#[tokio::test]
async fn a_reindex_copies_what_its_search_means(#[case] search: Value, #[case] copied: &[&str]) {
    let source = index_with_documents("reindex-search").await;
    let dest = unique_name("reindex-search-to");
    let mapping =
        json!({"mappings": {"properties": {"x": {"type": "long"}, "s": {"type": "keyword"}}}});
    let made = put_index(&dest, Some(&mapping)).await;
    assert_eq!(made.status(), StatusCode::OK);
    let mut from = search;
    from["index"] = source.as_str().into();

    let body = json!({"source": from, "dest": {"index": dest}, "max_docs": 2}).to_string();
    let answer = ok("POST", "/_reindex?refresh=true", Some(&body)).await;

    let there = ids(&dest).await;
    delete_index_quietly(&source).await;
    delete_index_quietly(&dest).await;
    assert_eq!(there, copied);
    assert_eq!(answer["created"], copied.len(), "{answer}");
}

#[rstest]
#[case::from("", json!({"from": 1}), 400, SCROLLED,
    "Validation Failed: 1: using [from] is not allowed in a scroll context;2: from is not supported in this context;")]
#[case::from_zero("", json!({"from": 0}), 400, SCROLLED,
    "Validation Failed: 1: from is not supported in this context;")]
#[case::no_size("", json!({"size": 0}), 400, SCROLLED,
    "Validation Failed: 1: [size] cannot be [0] in a scroll context;")]
#[case::fewer_hits_counted("", json!({"track_total_hits": 5}), 400, SCROLLED,
    "Validation Failed: 1: disabling [track_total_hits] is not allowed in a scroll context;")]
#[case::rescored("", json!({"rescore": {"query": {"rescore_query": {"match_all": {}}}}}), 400, SCROLLED,
    "Validation Failed: 1: using [rescore] is not allowed in a scroll context;")]
#[case::no_stored_fields("", json!({"stored_fields": ["_none_"]}), 400, SCROLLED,
    "Validation Failed: 1: stored_fields is not supported in this context;")]
#[case::by_shard("", json!({"sort": "_shard_doc"}), 400, SCROLLED,
    "Validation Failed: 1: _shard_doc cannot be used with scroll. Use PIT + search_after instead.;\
     2: _shard_doc is only supported with point-in-time (PIT). Add a PIT or remove _shard_doc.;")]
#[case::sliced_twice("?slices=2", json!({"slice": {"id": 0, "max": 2}}), 400, SCROLLED,
    "Validation Failed: 1: can't specify both manual and automatic slicing at the same time;")]
#[case::sliced_twice_by_itself("?slices=auto", json!({"slice": {"id": 0, "max": 2}}), 400, SCROLLED,
    "Validation Failed: 1: can't specify both manual and automatic slicing at the same time;")]
#[case::several("?slices=2", json!({"from": 0, "size": 0, "slice": {"id": 0, "max": 2}}), 400, SCROLLED,
    "Validation Failed: 1: [size] cannot be [0] in a scroll context;2: from is not supported in this context;\
     3: can't specify both manual and automatic slicing at the same time;")]
#[case::after_a_hit("", json!({"sort": "x", "search_after": [1]}), 500, "search_phase_execution_exception",
    "all shards failed")]
#[case::collapsed("", json!({"collapse": {"field": "x"}}), 500, "search_phase_execution_exception",
    "all shards failed")]
#[case::an_unknown_sort("", json!({"sort": "nope"}), 400, "search_phase_execution_exception", "all shards failed")]
#[case::no_slices("?slices=0", json!({}), 400, "illegal_argument_exception",
    r#"[slices] must be a positive integer or the string "auto", but was [0]"#)]
#[case::unreadable_slices("?slices=zz", json!({}), 400, "illegal_argument_exception",
    r#"[slices] must be a positive integer or the string "auto", but was [zz]"#)]
#[case::an_unreadable_time("?timeout=zz", json!({}), 400, "illegal_argument_exception",
    "failed to parse setting [timeout] with value [zz] as a time value: unit is missing or unrecognized")]
#[case::an_unreadable_scroll("?scroll=zz", json!({}), 400, "illegal_argument_exception",
    "failed to parse setting [scroll] with value [zz] as a time value: unit is missing or unrecognized")]
#[tokio::test]
async fn what_a_scroll_refuses_is_refused(
    #[case] parameters: &str,
    #[case] body: Value,
    #[case] status: u16,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let index = index_with_documents("by-query-refused").await;
    let mut source = body.clone();
    source["index"] = index.as_str().into();
    let copy = json!({"source": source, "dest": {"index": format!("{index}-to")}}).to_string();

    let deleted = format!("/{index}/_delete_by_query{parameters}");
    let deleted = refused("POST", &deleted, Some(&every(&body))).await;
    let copied = refused("POST", &format!("/_reindex{parameters}"), Some(&copy)).await;

    let left = ids(&index).await.len();
    delete_index_quietly(&index).await;
    let refusal = (status, kind.to_owned(), reason.to_owned());
    assert_eq!(deleted, refusal);
    assert_eq!(copied, refusal);
    assert_eq!(left, 5);
}

#[tokio::test]
async fn a_point_in_time_names_the_indices_itself() {
    let body = every(&json!({"pit": {"id": "a"}}));

    let answer = refused("POST", "/by-query-pinned/_delete_by_query", Some(&body)).await;

    let reason = "Validation Failed: 1: [indices] cannot be used with point in time;";
    assert_eq!(answer, (400, SCROLLED.to_owned(), reason.to_owned()));
}

#[rstest]
#[case::terminate_after_below_zero("terminate_after=-1", "terminateAfter must be > 0")]
#[case::an_unreadable_terminate_after(
    "terminate_after=zz",
    "Failed to parse int parameter [terminate_after] with value [zz]"
)]
#[case::an_unreadable_search_timeout(
    "search_timeout=zz",
    "failed to parse setting [search_timeout] with value [zz] as a time value: unit is missing or unrecognized"
)]
#[case::fewer_than_the_slices("slices=2&max_docs=1", "[max_docs] should be >= [slices]")]
#[tokio::test]
async fn a_parameter_that_cannot_be_read_is_refused(
    #[case] parameters: &str,
    #[case] reason: &str,
) {
    let index = index_with_documents("by-query-parameter").await;

    let path = format!("/{index}/_delete_by_query?{parameters}");
    let answer = refused("POST", &path, Some(&every(&json!({})))).await;

    delete_index_quietly(&index).await;
    let kind = "illegal_argument_exception".to_owned();
    assert_eq!(answer, (400, kind, reason.to_owned()));
}

#[rstest]
#[case::no_source(json!({"_source": false}), SCROLLED,
    "Validation Failed: 1: _source:false is not supported in this context;")]
#[case::pinned(json!({"pit": {"id": "a"}}), SCROLLED,
    "Validation Failed: 1: using [point in time] is not allowed in a scroll context;")]
#[case::an_unknown_part(json!({"nope": 1}), "x_content_parse_exception",
    "[1:90] [reindex] failed to parse field [source]")]
#[case::an_unreadable_part(json!({"timeout": "zz"}), "x_content_parse_exception",
    "[1:96] [reindex] failed to parse field [source]")]
#[tokio::test]
async fn a_source_that_cannot_be_is_refused(
    #[case] source: Value,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let mut source = source;
    source["index"] = "reindex-source-that-is-not-there".into();

    let body = json!({"source": source, "dest": {"index": "nowhere"}}).to_string();
    let answer = refused("POST", "/_reindex", Some(&body)).await;

    assert_eq!(answer, (400, kind.to_owned(), reason.to_owned()));
}
