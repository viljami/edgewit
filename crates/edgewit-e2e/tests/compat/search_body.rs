//! `post_filter`, `min_score`, `terminate_after` and `indices_boost` of a search, and the first three's `_count`
//! parameters.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
};

/// Two indices of one shard with the same eight documents: `n` is 0 to 7, `k` is `a` for the even ones and `b` for
/// the odd, and `fox` is in the first three `t` of four. In a request, `ONE` and `TWO` name them, `ALSO` an alias of
/// the second.
struct Two {
    one: String,
    two: String,
}

impl Two {
    async fn new() -> Self {
        let two = Self {
            one: unique_name("search-body-one"),
            two: unique_name("search-body-two"),
        };
        for (index, aliases) in [
            (&two.one, json!({})),
            (&two.two, json!({(two.alias()): {}})),
        ] {
            let body = json!({
                "settings": {"number_of_shards": 1, "number_of_replicas": 0},
                "aliases": aliases,
                "mappings": {"properties": {
                    "t": {"type": "text"}, "n": {"type": "integer"}, "k": {"type": "keyword"},
                }},
            });
            assert_eq!(put_index(index, Some(&body)).await.status(), StatusCode::OK);
            let lines: Vec<String> = (0..8)
                .flat_map(|n| {
                    let text = ["fox", "fox dog", "quick fox dog", "cat"][n % 4];
                    let key = ["a", "b"][n % 2];
                    [
                        json!({"index": {"_id": n.to_string()}}).to_string(),
                        json!({"t": text, "n": n, "k": key}).to_string(),
                    ]
                })
                .collect();
            let lines = lines.join("\n") + "\n";
            let path = format!("/{index}/_bulk?refresh=true");
            let (_, answer) = call("POST", &path, Some(&lines)).await;
            assert_eq!(answer["errors"], json!(false), "{answer}");
        }
        two
    }

    fn alias(&self) -> String {
        format!("{}-alias", self.two)
    }

    fn named(&self, text: &str) -> String {
        text.replace("ONE", &self.one)
            .replace("TWO", &self.two)
            .replace("ALSO", &self.alias())
    }

    async fn drop(self) {
        delete_index_quietly(&self.one).await;
        delete_index_quietly(&self.two).await;
    }

    /// `body` on `path`, both with the names in.
    async fn ask(&self, path: &str, body: &Value) -> (StatusCode, Value) {
        let body = self.named(&body.to_string());
        call("POST", &self.named(path), Some(&body)).await
    }
}

/// The answer to `body` on `path`.
async fn asked(path: &str, body: &Value) -> (StatusCode, Value) {
    let two = Two::new().await;
    let answer = two.ask(path, body).await;
    two.drop().await;
    answer
}

/// The `_id`s of the hits of `answer` with their scores.
fn hits(answer: &Value) -> Value {
    let hits = answer["hits"]["hits"].as_array().into_iter().flatten();
    hits.map(|hit| json!([hit["_id"], hit["_score"]])).collect()
}

fn ids(answer: &Value) -> Vec<&str> {
    let hits = answer["hits"]["hits"].as_array().unwrap();
    hits.iter()
        .map(|hit| hit["_id"].as_str().unwrap())
        .collect()
}

/// The aggregations every case asks for: a count by `k`, and the sum of `n`.
fn aggs() -> Value {
    json!({"k": {"terms": {"field": "k"}}, "s": {"sum": {"field": "n"}}})
}

/// What [`aggs`] found: the documents with `a`, those with `b`, and the sum.
fn aggregated(answer: &Value) -> (i64, i64, f64) {
    let buckets = answer["aggregations"]["k"]["buckets"].as_array().unwrap();
    let count = |key: &str| {
        let bucket = buckets.iter().find(|bucket| bucket["key"] == key);
        bucket.map_or(0, |bucket| bucket["doc_count"].as_i64().unwrap())
    };
    let sum = answer["aggregations"]["s"]["value"].as_f64().unwrap();
    (count("a"), count("b"), sum)
}

/// Which documents show, how many there are, and what the aggregations see.
#[rstest]
#[case::post_filter_leaves_the_aggregations(
    json!({"post_filter": {"term": {"k": "a"}}}), &["0", "2", "4", "6"], 4, (4, 4, 28.0)
)]
#[case::post_filter_without_hits(json!({"post_filter": {"term": {"k": "a"}}, "size": 0}), &[], 4, (4, 4, 28.0))]
#[case::min_score_takes_from_the_aggregations(
    json!({"min_score": 0.12, "query": {"match": {"t": "fox"}}}), &["0", "4", "1", "5"], 4, (2, 2, 10.0)
)]
#[case::min_score_with_a_sort(
    json!({"min_score": 0.12, "query": {"match": {"t": "fox"}}, "sort": [{"n": "desc"}]}),
    &["5", "4", "1", "0"], 4, (2, 2, 10.0)
)]
#[case::min_score_without_hits(
    json!({"min_score": 0.12, "query": {"match": {"t": "fox"}}, "size": 0}), &[], 4, (2, 2, 10.0)
)]
#[case::min_score_is_the_least(json!({"min_score": 1, "size": 2}), &["0", "1"], 8, (4, 4, 28.0))]
#[case::min_score_above_all(json!({"min_score": 1.01}), &[], 0, (0, 0, 0.0))]
#[case::min_score_below_zero(json!({"min_score": -1, "size": 1}), &["0"], 8, (4, 4, 28.0))]
#[case::min_score_and_post_filter(
    json!({"min_score": 0.12, "query": {"match": {"t": "fox"}}, "post_filter": {"range": {"n": {"gte": 4}}}}),
    &["4", "5"], 2, (2, 2, 10.0)
)]
#[case::zero_never_terminates(json!({"terminate_after": 0, "size": 1}), &["0"], 8, (4, 4, 28.0))]
#[tokio::test]
async fn the_hits_and_the_aggregations(
    #[case] body: Value,
    #[case] found: &[&str],
    #[case] total: u64,
    #[case] seen: (i64, i64, f64),
) {
    let mut body = body;
    body["aggs"] = aggs();
    let (status, answer) = asked("/ONE/_search", &body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(ids(&answer), found);
    assert_eq!(
        answer["hits"]["total"],
        json!({"value": total, "relation": "eq"})
    );
    assert_eq!(aggregated(&answer), seen);
    assert_eq!(answer.get("terminated_early"), None);
}

/// Where a search stops, and whether it says so.
#[rstest]
#[case::at_the_limit(json!({"terminate_after": 3}), &["0", "1", "2"], 3, true, (2, 1, 3.0))]
#[case::a_text(json!({"terminate_after": "3"}), &["0", "1", "2"], 3, true, (2, 1, 3.0))]
#[case::a_fraction(json!({"terminate_after": 1.7}), &["0"], 1, true, (1, 0, 0.0))]
#[case::below_zero(json!({"terminate_after": -1}), &[], 0, true, (0, 0, 0.0))]
#[case::as_many_as_there_are(
    json!({"terminate_after": 8, "size": 1}), &["0"], 8, false, (4, 4, 28.0)
)]
#[case::the_first_documents_and_not_the_best(
    json!({"terminate_after": 3, "sort": [{"n": "desc"}]}), &["2", "1", "0"], 3, true, (2, 1, 3.0)
)]
#[case::post_filter_counts_what_it_takes(
    json!({"terminate_after": 3, "post_filter": {"term": {"k": "b"}}}), &["1", "3", "5"], 3, true, (4, 3, 21.0)
)]
#[case::min_score_counts_what_it_takes(
    json!({"terminate_after": 3, "min_score": 0.12, "query": {"match": {"t": "fox"}}}),
    &["0", "4", "1"], 3, true, (2, 1, 5.0)
)]
#[case::nothing_found(
    json!({"terminate_after": 1, "query": {"term": {"k": "z"}}}), &[], 0, false, (0, 0, 0.0)
)]
#[case::no_hits_of_a_query_counted_whole(
    json!({"terminate_after": 3, "size": 0}), &[], 8, true, (2, 1, 3.0)
)]
#[case::no_hits_of_a_term(
    json!({"terminate_after": 1, "size": 0, "query": {"term": {"k": "a"}}}), &[], 4, true, (1, 0, 0.0)
)]
#[case::no_hits_of_a_text(
    json!({"terminate_after": 1, "size": 0, "query": {"match": {"t": "fox"}}}), &[], 6, true, (1, 0, 0.0)
)]
#[case::no_hits_of_a_range(
    json!({"terminate_after": 1, "size": 0, "query": {"range": {"n": {"gte": 2}}}}), &[], 6, true, (1, 0, 2.0)
)]
#[case::no_hits_of_a_single_filter(
    json!({"terminate_after": 1, "size": 0, "query": {"bool": {"filter": [{"term": {"k": "a"}}]}}}),
    &[], 4, true, (1, 0, 0.0)
)]
#[case::no_hits_of_two_clauses(
    json!({"terminate_after": 1, "size": 0, "query": {"bool": {"filter": [
        {"term": {"k": "a"}}, {"range": {"n": {"gte": 2}}},
    ]}}}),
    &[], 1, true, (1, 0, 2.0)
)]
#[tokio::test]
async fn terminate_after(
    #[case] body: Value,
    #[case] found: &[&str],
    #[case] total: u64,
    #[case] early: bool,
    #[case] seen: (i64, i64, f64),
) {
    let mut body = body;
    body["aggs"] = aggs();
    let (status, answer) = asked("/ONE/_search", &body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(ids(&answer), found);
    assert_eq!(
        answer["hits"]["total"],
        json!({"value": total, "relation": "eq"})
    );
    assert_eq!(answer["terminated_early"], json!(early));
    assert_eq!(aggregated(&answer), seen);
}

#[tokio::test]
async fn terminate_after_is_of_each_shard() {
    let (status, answer) = asked("/ONE,TWO/_search", &json!({"terminate_after": 3})).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(ids(&answer), ["0", "1", "2", "0", "1", "2"]);
    assert_eq!(
        answer["hits"]["total"],
        json!({"value": 6, "relation": "eq"})
    );
    assert_eq!(answer["terminated_early"], json!(true));
}

/// `track_total_hits` still says how far to count.
#[rstest]
#[case::terminated(json!({"terminate_after": 3, "track_total_hits": 2}), json!({"value": 2, "relation": "gte"}), 3)]
#[case::no_total(json!({"terminate_after": 3, "track_total_hits": false}), Value::Null, 3)]
#[case::post_filter(
    json!({"post_filter": {"term": {"k": "a"}}, "track_total_hits": 2}), json!({"value": 2, "relation": "gte"}), 4
)]
#[case::min_score(json!({"min_score": 0.5, "track_total_hits": 2}), json!({"value": 2, "relation": "gte"}), 8)]
#[tokio::test]
async fn the_total_is_tracked_as_far(
    #[case] body: Value,
    #[case] total: Value,
    #[case] shown: usize,
) {
    let (status, answer) = asked("/ONE/_search", &body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["hits"]["total"], total);
    assert_eq!(ids(&answer).len(), shown);
}

/// The URL's `terminate_after` replaces the body's.
#[tokio::test]
async fn terminate_after_in_the_url() {
    let body = json!({"terminate_after": 5});
    let (status, answer) = asked("/ONE/_search?terminate_after=2", &body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(ids(&answer), ["0", "1"]);
    assert_eq!(answer["terminated_early"], json!(true));
}

/// Which hits are first, with their scores.
#[rstest]
#[case::a_list(json!({"indices_boost": [{"TWO": 2}]}), json!([["0", 2.0], ["1", 2.0]]), 2.0)]
#[case::an_object(json!({"indices_boost": {"TWO": 2, "ONE": 3}}), json!([["0", 3.0], ["1", 3.0]]), 3.0)]
#[case::an_alias(json!({"indices_boost": [{"ALSO": 1.7}]}), json!([["0", 1.7], ["1", 1.7]]), 1.7)]
#[case::the_first_that_names_it_counts(
    json!({"indices_boost": [{"search-body-*": 2}, {"TWO": 5}]}), json!([["0", 2.0], ["1", 2.0]]), 2.0
)]
#[case::a_pattern_of_nothing(json!({"indices_boost": [{"nothing-like-*": 2}]}), json!([["0", 1.0], ["1", 1.0]]), 1.0)]
#[case::nothing(json!({"indices_boost": []}), json!([["0", 1.0], ["1", 1.0]]), 1.0)]
#[case::text(
    json!({"indices_boost": [{"TWO": 2}], "query": {"match": {"t": "fox"}}}),
    json!([["0", 0.358_733_33], ["4", 0.358_733_33]]), 0.358_733_33
)]
#[case::min_score_is_after_it(
    json!({"indices_boost": [{"TWO": 2}], "query": {"match": {"t": "fox"}}, "min_score": 0.3}),
    json!([["0", 0.358_733_33], ["4", 0.358_733_33]]), 0.358_733_33
)]
#[case::a_boost_goes_into_the_score_before_it_is_rounded(
    json!({"indices_boost": [{"TWO": 1.7}], "query": {"match": {"t": "fox"}}}),
    json!([["0", 0.304_923_36], ["4", 0.304_923_36]]), 0.304_923_36
)]
#[case::a_sort_with_scores(
    json!({"indices_boost": [{"TWO": 2}], "sort": ["n"], "track_scores": true}), json!([["0", 1.0], ["0", 2.0]]), 2.0
)]
#[tokio::test]
async fn indices_boost(#[case] body: Value, #[case] found: Value, #[case] best: f64) {
    let mut body = body;
    body["size"] = json!(2);
    let (status, answer) = asked("/ONE,TWO/_search", &body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(hits(&answer), found);
    assert_eq!(answer["hits"]["max_score"], json!(best));
}

/// Collapsed hits, `top_hits` and `filters` see the same documents and scores.
#[tokio::test]
async fn searches_within_a_search() {
    let two = Two::new().await;
    let collapsed = json!({
        "collapse": {"field": "k", "inner_hits": {"name": "same"}}, "post_filter": {"range": {"n": {"gte": 3}}},
    });
    let (_, collapsed) = two.ask("/ONE/_search", &collapsed).await;
    let within = json!({
        "indices_boost": [{"TWO": 2}], "query": {"match": {"t": "fox"}}, "min_score": 0.25,
        "post_filter": {"term": {"k": "z"}},
        "aggs": {
            "k": {"terms": {"field": "k"}, "aggs": {"top": {"top_hits": {"size": 1}}}},
            "f": {"filters": {"filters": {"low": {"range": {"n": {"lt": 4}}}}}},
        },
    });
    let (_, within) = two.ask("/ONE,TWO/_search", &within).await;
    two.drop().await;
    assert_eq!(hits(&collapsed), json!([["3", 1.0], ["4", 1.0]]));
    assert_eq!(collapsed["hits"]["total"]["value"], json!(5));
    let same = &collapsed["hits"]["hits"][1]["inner_hits"]["same"];
    assert_eq!(ids(same), ["4", "6"]);
    assert_eq!(hits(&within), json!([]));
    let buckets = &within["aggregations"]["k"]["buckets"];
    assert_eq!(buckets[0]["doc_count"], json!(2));
    assert_eq!(hits(&buckets[0]["top"]), json!([["0", 0.358_733_33]]));
    assert_eq!(hits(&buckets[1]["top"]), json!([["1", 0.279_503_9]]));
    let filters = &within["aggregations"]["f"]["buckets"];
    assert_eq!(filters["low"]["doc_count"], json!(2));
}

/// Documents of two indices with the same `_id` are not mistaken for each other.
#[tokio::test]
async fn collapse_over_two_indices() {
    let body = json!({"collapse": {"field": "k"}, "indices_boost": [{"TWO": 2}]});
    let (status, answer) = asked("/ONE,TWO/_search", &body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(hits(&answer), json!([["0", 2.0], ["1", 2.0]]));
}

/// The inner hits of a `nested` query in `post_filter` show too.
#[tokio::test]
async fn inner_hits_of_a_post_filter() {
    let index = unique_name("search-body-nested");
    let mappings =
        json!({"mappings": {"properties": {"o": {"type": "nested"}, "n": {"type": "long"}}}});
    assert_eq!(
        put_index(&index, Some(&mappings)).await.status(),
        StatusCode::OK
    );
    let source = json!({"o": [{"v": 1}, {"v": 2}, {"v": 2}]}).to_string();
    let path = format!("/{index}/_doc/1?refresh=true");
    call("PUT", &path, Some(&source)).await;
    let body = json!({"post_filter": {"nested": {
        "path": "o", "query": {"term": {"o.v": 2}}, "inner_hits": {},
    }}});
    let path = format!("/{index}/_search");
    let (_, answer) = call("POST", &path, Some(&body.to_string())).await;
    delete_index_quietly(&index).await;
    let inner = &answer["hits"]["hits"][0]["inner_hits"]["o"]["hits"];
    assert_eq!(inner["total"]["value"], json!(2), "{answer}");
}

/// What a value none of them takes answers.
#[rstest]
#[case::empty_post_filter(json!({"post_filter": {}}), 400, "illegal_argument_exception")]
#[case::unknown_post_filter(json!({"post_filter": {"bogus": {}}}), 400, "parsing_exception")]
#[case::post_filter_list(json!({"post_filter": []}), 400, "parsing_exception")]
#[case::post_filter_of_text(json!({"post_filter": {"match": {"n": "x"}}}), 400, "query_shard_exception")]
#[case::min_score_text(json!({"min_score": "x"}), 400, "number_format_exception")]
#[case::min_score_null(json!({"min_score": null}), 400, "parsing_exception")]
#[case::min_score_object(json!({"min_score": {}}), 400, "parsing_exception")]
#[case::terminate_after_text(json!({"terminate_after": "x"}), 400, "number_format_exception")]
#[case::terminate_after_null(json!({"terminate_after": null}), 400, "parsing_exception")]
#[case::boost_of_a_missing_index(json!({"indices_boost": [{"nope": 2}]}), 404, "index_not_found_exception")]
#[case::boost_of_two_names(json!({"indices_boost": [{"ONE": 2, "TWO": 3}]}), 400, "parsing_exception")]
#[case::boost_as_text(json!({"indices_boost": [{"ONE": "2"}]}), 400, "parsing_exception")]
#[case::boost_of_a_name(json!({"indices_boost": "ONE"}), 400, "parsing_exception")]
#[case::boost_list_of_numbers(json!({"indices_boost": [1]}), 400, "parsing_exception")]
#[case::boost_of_nothing(json!({"indices_boost": [{}]}), 400, "parsing_exception")]
#[case::boost_below_zero(json!({"indices_boost": [{"ONE": -1}]}), 400, "illegal_argument_exception")]
#[tokio::test]
async fn refused(#[case] body: Value, #[case] code: u16, #[case] kind: &str) {
    let two = Two::new().await;
    let (status, answer) = two.ask("/ONE/_search", &body).await;
    let (one, second) = (two.one.clone(), two.two.clone());
    two.drop().await;
    let cause = &answer["error"]["root_cause"][0];
    assert_eq!(
        (status.as_u16(), cause["type"].as_str()),
        (code, Some(kind)),
        "{answer}"
    );
    let reason = cause["reason"].as_str().unwrap();
    let reason = reason.replace(&one, "ONE").replace(&second, "TWO");
    let name = std::thread::current().name().unwrap().to_owned();
    insta::with_settings!({snapshot_suffix => name.rsplit("::").next().unwrap()}, {
        insta::assert_snapshot!("search_body_refused", reason);
    });
}

/// `_count` takes `min_score` and `terminate_after` in the URL alone.
#[rstest]
#[case::plain("", 6, None)]
#[case::min_score("?min_score=0.12", 4, None)]
#[case::terminated("?terminate_after=2&min_score=0.12", 2, Some(true))]
#[case::counted_whole("?terminate_after=2", 6, Some(true))]
#[case::not_terminated("?terminate_after=100", 6, Some(false))]
#[case::zero("?terminate_after=0", 6, None)]
#[tokio::test]
async fn counted(#[case] params: &str, #[case] count: u64, #[case] early: Option<bool>) {
    let body = json!({"query": {"match": {"t": "fox"}}});
    let (status, answer) = asked(&format!("/ONE/_count{params}"), &body).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["count"], json!(count));
    assert_eq!(
        answer.get("terminated_early").and_then(Value::as_bool),
        early
    );
    let shards = json!({"total": 1, "successful": 1, "skipped": 0, "failed": 0});
    assert_eq!(answer["_shards"], shards);
}

#[rstest]
#[case::count_min_score("_count?min_score=x", json!({}), "Failed to parse float parameter [min_score] with value [x]")]
#[case::count_terminate("_count?terminate_after=-1", json!({}), "terminateAfter must be > 0")]
#[case::count_body("_count", json!({"min_score": 1}), "request does not support [min_score]")]
#[case::search_terminate("_search?terminate_after=-1", json!({}), "terminateAfter must be > 0")]
#[case::search_terminate_text(
    "_search?terminate_after=x", json!({}), "Failed to parse int parameter [terminate_after] with value [x]"
)]
#[tokio::test]
async fn refused_in_the_url(#[case] path: &str, #[case] body: Value, #[case] reason: &str) {
    let (status, answer) = asked(&format!("/ONE/{path}"), &body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(answer["error"]["reason"], json!(reason));
}
