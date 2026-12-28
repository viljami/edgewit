//! `significant_terms` and `significant_text`.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/significant-terms/>
//! <https://docs.opensearch.org/3.10/aggregations/bucket/significant-text/>

use std::fmt::Write;

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Map, Value, json};
use tokio::sync::Mutex;

use crate::{
    bucket_aggs::{with, x},
    call::{call, ok},
    filter_aggs::{aggregated, aggregated_by},
    index::{delete_index_quietly, put_index, unique_name},
};

/// Held while a search looks for copied words. OpenSearch 3.10.1 writes the hash of each word to one object that all its
/// threads share, so two at the same moment can read each other's, and a copy is missed.
static COPIES: Mutex<()> = Mutex::const_new(());

const WORDS: [&str; 11] = [
    "ash", "birch", "cedar", "elm", "fir", "hazel", "larch", "maple", "oak", "pine", "rowan",
];

/// A fresh index of `shards` shards with 120 reports of thefts, floods and fires. Floods have a cause, a level and words
/// of their own more often than the others.
pub async fn reports(shards: u32) -> String {
    let index = unique_name("reports");
    let body = json!({
        // A refresh amid the documents would make two segments, and OpenSearch looks for duplicate text in each alone.
        // Hidden, the index is also left out of the `POST /_refresh` of another test.
        // Sorted by their number, as a forced merge of OpenSearch may put the later segment first.
        "settings": {
            "number_of_shards": shards, "number_of_replicas": 0, "refresh_interval": -1, "index.hidden": true,
            "index.sort.field": "number",
        },
        "mappings": {"properties": {
            "number": {"type": "long"},
            "about": {"type": "text"}, "kind": {"type": "keyword"}, "causes": {"type": "keyword"},
            "level": {"type": "long"}, "x": {"type": "double"}, "ok": {"type": "boolean"}, "ip": {"type": "ip"},
            "day": {"type": "date"}, "words": {"type": "text", "fields": {"en": {"type": "text", "analyzer": "english"}}},
            "more": {"type": "text"}, "off": {"type": "keyword", "index": false},
            "team": {"properties": {"notes": {"type": "text"}}},
        }},
    });
    let created = put_index(&index, Some(&body)).await;
    assert_eq!(created.status(), StatusCode::OK);
    let mut bulk = String::new();
    for i in 0..120_usize {
        let kind = ["theft", "flood", "fire", "theft"][i % 4];
        let is_flood = kind == "flood";
        let mut words: Vec<&str> = (0..8).map(|n| WORDS[(i * (n + 1) + n * n) % 11]).collect();
        if is_flood {
            words.extend(["heavy", "rain", "rivers"]);
        }
        if i % 5 == 0 {
            words.extend("the same notice was sent to every house in the street".split(' '));
        }
        let words = words.join(" ");
        let mut doc = json!({
            "number": i,
            "about": if i % 3 == 0 { format!("{kind} {kind} report") } else { format!("{kind} report") },
            "kind": kind,
            "causes": [if is_flood && i % 8 == 1 { "storm" } else { WORDS[i % 7] }, WORDS[i * 5 % 11]],
            "level": if is_flood { i % 3 } else { i % 10 },
            "x": 1.5,
            "ok": !is_flood && i % 3 > 0,
            "ip": format!("10.0.0.{}", if is_flood { i % 3 } else { i % 9 }),
            "day": format!("2026-01-0{}", if is_flood { 1 + i % 2 } else { 1 + i % 9 }),
            "words": words,
            "more": [words, null, format!("{kind} {i}")],
            "off": kind,
            "team": {"notes": [format!("{words} again"), "a second note"]},
        });
        if i % 13 == 0 {
            doc["words"] = json!([words, "rain rain go away and come again another day"]);
        }
        writeln!(bulk, "{{\"index\":{{\"_id\":\"{i}\"}}}}\n{doc}").unwrap();
    }
    // Merged, as an OpenSearch node that is short of memory may write a segment amid the documents of a request. Searches
    // see the merged segment once the index is refreshed.
    for (path, body) in [
        ("_bulk?refresh=true", Some(&*bulk)),
        ("_forcemerge?max_num_segments=1", None),
        ("_refresh", None),
    ] {
        let (status, answer) = call("POST", &format!("/{index}/{path}"), body).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert_eq!(
            answer["_shards"]["failed"].as_u64().unwrap_or(0),
            0,
            "{answer}"
        );
    }
    let segments = ok("GET", &format!("/{index}/_segments"), None).await;
    for (shard, copies) in segments["indices"][&index]["shards"].as_object().unwrap() {
        assert_eq!(
            copies[0]["num_search_segments"], 1,
            "shard {shard} of {segments}"
        );
    }
    index
}

/// The answer of `index` to each of `requests`, aggregations of what matches `about` by the name of what they show.
/// It is asked one shard at a time, and for copied words by one test at a time: see `COPIES`.
pub async fn answers(
    index: String,
    about: &str,
    requests: impl IntoIterator<Item = (&str, Value)>,
) -> Value {
    let path = format!("/{index}/_search?max_concurrent_shard_requests=1");
    let query = json!({"match": {"about": about}});
    let mut shown = Map::new();
    for (name, aggs) in requests {
        let finds_copies = aggs.to_string().contains(r#""filter_duplicate_text":true"#);
        let alone = if finds_copies {
            Some(COPIES.lock().await)
        } else {
            None
        };
        let mut answer = aggregated_by(&path, &query, &aggs).await;
        drop(alone);
        order_ties(&mut answer);
        shown.insert(name.to_owned(), answer);
    }
    delete_index_quietly(&index).await;
    Value::Object(shown)
}

/// Puts the significant buckets in `shown` with the same score in the order of their keys: OpenSearch has them in any.
fn order_ties(shown: &mut Value) {
    match shown {
        Value::Object(fields) => {
            if let Some(Value::Array(buckets)) = fields.get_mut("buckets") {
                let score = |bucket: &Value| bucket["score"].as_f64().unwrap_or_default();
                if buckets.iter().all(|bucket| bucket["score"].is_f64()) {
                    buckets.sort_by(|a, b| {
                        let ties = || a["key"].to_string().cmp(&b["key"].to_string());
                        score(b).total_cmp(&score(a)).then_with(ties)
                    });
                }
            }
            fields.values_mut().for_each(order_ties);
        }
        Value::Array(items) => items.iter_mut().for_each(order_ties),
        _ => {}
    }
}

fn terms(body: Value) -> Value {
    x("significant_terms", body)
}

fn text(body: Value) -> Value {
    x("significant_text", body)
}

#[tokio::test]
async fn values_that_floods_have_more_often() {
    let shown = answers(
        reports(1).await,
        "flood",
        [
            ("keywords", terms(json!({"field": "causes"}))),
            ("whole numbers", terms(json!({"field": "level"}))),
            ("booleans", terms(json!({"field": "ok"}))),
            ("addresses", terms(json!({"field": "ip"}))),
            ("dates", terms(json!({"field": "day"}))),
            ("no field", terms(json!({"field": "none"}))),
        ],
    );
    insta::assert_json_snapshot!(shown.await);
}

#[tokio::test]
async fn the_scores_of_each_heuristic() {
    let by = |heuristic: &str, options: Value| {
        let mut body = json!({"field": "causes", "min_doc_count": 1, "size": 20});
        body[heuristic] = options;
        terms(body)
    };
    let others = json!({"include_negatives": true, "background_is_superset": true});
    let ratio = json!({"source": "params._subset_freq * 100 / (params._superset_freq + params.more)", "params": {"more": 3}});
    let shown = answers(
        reports(1).await,
        "flood",
        [
            ("jlh", by("jlh", json!({}))),
            ("mutual information", by("mutual_information", json!({}))),
            (
                "mutual information of all",
                by("mutual_information", others.clone()),
            ),
            ("chi square", by("chi_square", json!({}))),
            ("chi square of all", by("chi_square", others)),
            ("google distance", by("gnd", json!({}))),
            ("percentage", by("percentage", json!({}))),
            ("a script", by("script_heuristic", json!({"script": ratio}))),
        ],
    );
    insta::assert_json_snapshot!(shown.await);
}

#[tokio::test]
async fn which_significant_values_are_shown() {
    let with_options = |options: Value| {
        let mut body = json!({"field": "causes"});
        let fields = body.as_object_mut().unwrap();
        fields.extend(options.as_object().unwrap().clone());
        terms(body)
    };
    let background = json!({"terms": {"kind": ["flood", "fire"]}});
    let shown = answers(
        reports(1).await,
        "flood",
        [
            ("the best", with_options(json!({"size": 1}))),
            (
                "the best of a shard",
                with_options(json!({"shard_size": 1, "min_doc_count": 1})),
            ),
            (
                "of many documents",
                with_options(json!({"min_doc_count": 7})),
            ),
            (
                "of many documents of a shard",
                with_options(json!({"shard_min_doc_count": 7})),
            ),
            (
                "some",
                with_options(json!({"include": "[a-e].*", "exclude": "elm"})),
            ),
            (
                "among floods and fires",
                with_options(json!({"background_filter": background})),
            ),
        ],
    );
    insta::assert_json_snapshot!(shown.await);
}

#[tokio::test]
async fn inside_and_around_significant_values() {
    let causes = json!({"causes": {"significant_terms": {"field": "causes", "min_doc_count": 2}}});
    let shown = answers(
        reports(2).await,
        "flood",
        [
            (
                "metrics and buckets",
                with(
                    "significant_terms",
                    json!({"field": "causes"}),
                    json!({"level": {"avg": {"field": "level"}}, "days": {"terms": {"field": "day"}}}),
                ),
            ),
            (
                "in terms",
                with("terms", json!({"field": "level"}), causes.clone()),
            ),
            (
                "in a filter that finds nothing",
                with("filter", json!({"term": {"kind": "none"}}), causes.clone()),
            ),
            ("in global", with("global", json!({}), causes)),
        ],
    );
    insta::assert_json_snapshot!(shown.await);
}

#[tokio::test]
async fn words_that_floods_have_more_often() {
    // All of them, because which of those with the same score OpenSearch leaves out is random.
    let text = |mut body: Value| {
        body["size"] = 60.into();
        text(body)
    };
    let shown = answers(
        reports(1).await,
        "flood",
        [
            ("words", text(json!({"field": "words"}))),
            ("stems", text(json!({"field": "words.en"}))),
            ("of a keyword", text(json!({"field": "kind"}))),
            ("in an object", text(json!({"field": "team.notes"}))),
            (
                "from other fields",
                text(json!({"field": "words", "source_fields": ["more", "kind"]})),
            ),
            (
                "from one other field",
                text(json!({"field": "words", "source_fields": "team.notes"})),
            ),
            (
                "from no field",
                text(json!({"field": "words", "source_fields": ["none"]})),
            ),
            (
                "some, by another score",
                text(
                    json!({"field": "words", "include": "[a-r].*", "exclude": "rain", "chi_square": {}}),
                ),
            ),
            (
                "among floods and fires",
                text(
                    json!({"field": "words", "background_filter": {"terms": {"kind": ["flood", "fire"]}}}),
                ),
            ),
        ],
    );
    insta::assert_json_snapshot!(shown.await);
}

/// Six words in a row that were in another text, or earlier in the same, do not count.
#[tokio::test]
async fn copied_words() {
    let words = |field: &str, drops: bool| {
        text(
            json!({"field": field, "filter_duplicate_text": drops, "min_doc_count": 1, "size": 60, "percentage": {}}),
        )
    };
    let shown = answers(
        reports(1).await,
        "flood",
        [
            ("with copies", words("words", false)),
            ("without copies", words("words", true)),
            ("of several values", words("team.notes", true)),
            (
                "in each bucket",
                with(
                    "terms",
                    json!({"field": "level"}),
                    json!({"words": {"significant_text": {"field": "words", "filter_duplicate_text": true, "size": 60}}}),
                ),
            ),
        ],
    );
    insta::assert_json_snapshot!(shown.await);
}

#[tokio::test]
async fn refused_significant_values() {
    let field = |options: Value| {
        let mut body = json!({"field": "causes"});
        let fields = body.as_object_mut().unwrap();
        fields.extend(options.as_object().unwrap().clone());
        body
    };
    let background = json!({"term": {"kind": "fire"}});
    let shown = answers(
        reports(1).await,
        "flood",
        [
            ("no field", terms(json!({}))),
            ("fractions", terms(json!({"field": "x"}))),
            ("a text", terms(json!({"field": "words"}))),
            ("not indexed", terms(json!({"field": "off"}))),
            ("no value", terms(field(json!({"size": 0})))),
            (
                "fewer than no documents",
                terms(field(json!({"min_doc_count": -1}))),
            ),
            ("an unknown option", terms(field(json!({"order": "x"})))),
            (
                "an unknown hint",
                terms(field(json!({"execution_hint": "x"}))),
            ),
            (
                "an unknown option of a heuristic",
                terms(field(json!({"chi_square": {"x": 1}}))),
            ),
            (
                "a background without the floods",
                terms(field(json!({"background_filter": background}))),
            ),
            (
                "a pattern for numbers",
                terms(json!({"field": "level", "include": "1.*"})),
            ),
            (
                "aggregations inside words",
                with(
                    "significant_text",
                    json!({"field": "words"}),
                    json!({"level": {"avg": {"field": "level"}}}),
                ),
            ),
            (
                "words with a hint",
                text(json!({"field": "words", "execution_hint": "map"})),
            ),
            (
                "words with a missing value",
                text(json!({"field": "words", "missing": "x"})),
            ),
            (
                "words of fields without names",
                text(json!({"field": "words", "source_fields": 1})),
            ),
        ],
    );
    insta::assert_json_snapshot!(shown.await);
}

/// A `variable_width_histogram` joins buckets while it collects and again before it answers. What is in one is still
/// compared with each document of the index once. OpenSearch counts the values themselves in the wrong bucket there.
#[rstest]
#[case::of_a_shard(1, [24, 18, 18])]
#[case::of_three_shards(3, [20, 18, 22])]
#[tokio::test]
async fn the_background_of_joined_buckets(#[case] shards: u32, #[case] documents: [u64; 3]) {
    let index = reports(shards).await;
    let inside = json!({"some": {"significant_terms": {"field": "level"}}});
    let asked = json!({"field": "level", "buckets": 3, "shard_size": 6, "initial_buffer": 12});
    let aggs = json!({"x": {"variable_width_histogram": asked, "aggs": inside}});
    let answer = aggregated(&index, &json!({"match": {"about": "theft"}}), &aggs).await;
    delete_index_quietly(&index).await;

    let buckets = answer["x"]["buckets"].as_array().unwrap();
    let counts: Vec<_> = buckets
        .iter()
        .map(|bucket| (&bucket["some"]["doc_count"], &bucket["some"]["bg_count"]))
        .collect();
    let all = json!(120);
    let documents = documents.map(Value::from);
    let expected: Vec<_> = documents.iter().map(|count| (count, &all)).collect();
    assert_eq!(counts, expected, "{answer}");
}

/// Their documents count neither with the others nor in the background, whichever index answers first.
#[rstest]
#[case::first("a-without")]
#[case::last("z-without")]
#[tokio::test]
async fn documents_of_an_index_without_the_field(#[case] name: &str) {
    let index = reports(1).await;
    let other = unique_name(name);
    let path = format!("/{other}/_doc/1?refresh=true");
    let (status, answer) = call("PUT", &path, Some(r#"{"about": "flood"}"#)).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    let aggs = json!({"x": {"significant_terms": {"field": "kind"}}});
    let both = format!("{index},{other}");
    let answer = aggregated(&both, &json!({"match": {"about": "flood"}}), &aggs).await;
    delete_index_quietly(&index).await;
    delete_index_quietly(&other).await;

    let counts = (&answer["x"]["doc_count"], &answer["x"]["bg_count"]);
    assert_eq!(counts, (&json!(30), &json!(120)), "{answer}");
}
