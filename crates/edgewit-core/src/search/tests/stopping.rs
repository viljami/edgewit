//! Searches that stop at their `timeout` (ADR 0115): what they found by then is right, and nothing more is claimed.

use std::fmt::Write as _;

use super::*;
use crate::{
    create_body::CreateBody,
    stop::{Signal, listening},
};

/// More than a search reads between two looks at the clock.
const DOCS: usize = 3000;

/// Index `many`, of three shards, with [`DOCS`] documents: `k` = `v0`, `v1`, ... and `n`.
fn many() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "k": {"type": "keyword"}, "n": {"type": "long"}, "t": {"type": "text"}
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    for n in 0..DOCS {
        let mut text = "every one".to_owned();
        write!(text, " word{n}").unwrap();
        items.put(
            &n.to_string(),
            &json!({"k": format!("v{n}"), "n": n, "t": text}),
        );
    }
    items.engine.refresh("items").unwrap();
    items
}

/// `body` with no time at all.
fn at_once(mut body: Value) -> Value {
    body["timeout"] = json!("0ms");
    body
}

#[rstest]
#[case::by_score(json!({"query": {"match": {"t": "every"}}}))]
#[case::by_both_terms(json!({"query": {"match": {"t": {"query": "every one", "operator": "and"}}}}))]
#[case::phrase(json!({"query": {"match_phrase": {"t": "every one"}}}))]
#[case::by_number(json!({"sort": [{"n": "desc"}]}))]
#[case::by_keyword(json!({"sort": [{"k": "desc"}]}))]
#[case::no_hits_kept(json!({"size": 0, "aggs": {"m": {"max": {"field": "n"}}}}))]
#[case::hits_and_aggs(json!({"size": 5, "aggs": {"m": {"max": {"field": "n"}}}}))]
#[case::regexp(json!({"query": {"regexp": {"k": "v.*"}}}))]
#[case::wildcard(json!({"query": {"wildcard": {"k": "v*1*"}}}))]
#[case::fuzzy(json!({"query": {"fuzzy": {"k": {"value": "v10", "max_expansions": 5000}}}}))]
fn a_search_without_time_stops_early_and_says_so(#[case] mut body: Value) {
    let items = many();
    body["track_total_hits"] = json!(true);
    let whole = items.search(&body).unwrap();
    assert!(!whole.timed_out);

    let late = items.search(&at_once(body)).unwrap();
    assert!(late.timed_out);
    assert!(late.total.unwrap().0 < whole.total.unwrap().0);
    assert_eq!(late.aggregations.is_some(), whole.aggregations.is_some());
}

/// A script can take long for one document, so the clock is looked at after each.
#[rstest]
#[case::query(json!({"query": {"script": {"script": "doc['n'].value >= 0"}}}))]
#[case::score(json!({"query": {"script_score": {"query": {"match_all": {}}, "script": {"source": "1"}}}}))]
#[case::function(json!({"query": {"function_score": {"script_score": {"script": "1"}}}}))]
#[case::sort(json!({"sort": {"_script": {"type": "number", "script": "doc['n'].value"}}}))]
fn a_script_stops_after_a_document(#[case] mut body: Value) {
    let items = many();
    body["track_total_hits"] = json!(true);
    let whole = items.search(&body).unwrap();
    assert_eq!((whole.timed_out, whole.total.unwrap().0), (false, 3000));

    let late = items.search(&at_once(body)).unwrap();
    let total = late.total.unwrap().0;
    assert!(late.timed_out);
    assert!(total <= 3 * 64, "{total}");
}

/// The script fails for each document but the first ones of a shard, so it shows if it runs on after the time is up.
#[rstest]
#[case::score(json!({"script_score": {"query": {"match_all": {}}, "script": {"source": FAILS_LATER}}}))]
#[case::function(json!({"function_score": {"script_score": {"script": FAILS_LATER}}}))]
#[case::inside(json!({"bool": {
    "must": [{"match": {"t": "every"}}],
    "should": [{"script_score": {"query": {"match_all": {}}, "script": {"source": FAILS_LATER}}}],
}}))]
fn a_script_that_scores_runs_no_longer(#[case] query: Value) {
    let items = many();
    let body = json!({"query": query});
    assert!(items.search(&body).is_err());
    assert!(items.search(&at_once(body)).unwrap().timed_out);
}

/// So does the script of a similarity, which fails for a longer text than those it was tried with.
#[test]
fn a_similarity_runs_no_longer() {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let source = "if (doc.length > 25) { throw new IllegalArgumentException('late') } 1.0";
    let body = json!({
        "settings": {"similarity": {"s": {"type": "scripted", "script": {"source": source}}}},
        "mappings": {"properties": {"t": {"type": "text", "similarity": "s"}}},
    });
    let body = CreateBody::parse(body.to_string().as_bytes()).unwrap();
    let mut meta = IndexMeta::new("items").unwrap();
    (meta.settings, meta.mappings) = (body.settings, body.mappings);
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    for n in 0..100 {
        let words = if n < 50 { 1 } else { 30 };
        items.put(&n.to_string(), &json!({"t": "every ".repeat(words)}));
    }
    items.engine.refresh("items").unwrap();
    let body = json!({"query": {"match": {"t": "every"}}});
    assert!(items.search(&body).is_err());
    assert!(items.search(&at_once(body)).unwrap().timed_out);
}

const FAILS_LATER: &str =
    "if (doc['n'].value > 100) { throw new IllegalArgumentException('late') } 1";

/// What a search found in its time is scored again after it.
#[test]
fn a_late_search_scores_its_hits_again() {
    let items = many();
    let body = json!({
        "query": {"function_score": {"script_score": {"script": "1"}}},
        "rescore": {"window_size": 10, "query": {"rescore_query": {
            "function_score": {"script_score": {"script": "5"}}
        }}},
    });
    let late = items.search(&at_once(body)).unwrap();
    assert!(late.timed_out);
    let scores = late.hits.iter().map(|hit| &hit["_score"]);
    assert!(
        scores.clone().all(|score| *score == json!(6.0)),
        "{:?}",
        late.hits
    );
}

/// An aggregation gets its documents in blocks, and its script stops inside of one.
#[rstest]
#[case::values(json!({"stats": {"script": "doc['n'].value"}}), "/m/count")]
#[case::metric(json!({"scripted_metric": {
    "init_script": "state.n = 0", "map_script": "state.n++", "combine_script": "state.n",
    "reduce_script": "int all = 0; for (n in states) { if (n != null) { all += n } } all",
}}), "/m/value")]
fn a_script_stops_inside_a_block(#[case] agg: Value, #[case] count: &str) {
    let items = many();
    let body = json!({"size": 0, "aggs": {"m": agg}});
    let counted = |found: SearchResult| {
        let found = Value::Object(found.aggregations.unwrap());
        found.pointer(count).unwrap().as_u64()
    };
    assert_eq!(counted(items.search(&body).unwrap()), Some(3000));

    let late = items.search(&at_once(body)).unwrap();
    assert!(late.timed_out);
    let ran = counted(late);
    assert!(ran <= Some(3), "{ran:?}");
}

#[test]
fn a_search_that_stopped_inside_must_not_takes_no_wrong_hit() {
    let items = many();
    // Every document but one is excluded, by an expansion that has no time to end.
    let body = json!({"size": 100, "query": {"bool": {
        "must": {"match_all": {}},
        "must_not": {"regexp": {"k": "v(.*[1-9]|.+)"}},
    }}});
    let late = items.search(&at_once(body)).unwrap();
    assert!(late.timed_out);
    assert_eq!(late.hits, Vec::<Value>::new());
}

#[test]
fn a_search_shorter_than_one_look_at_the_clock_is_never_late() {
    let result = items().search(&at_once(json!({}))).unwrap();
    assert!(!result.timed_out);
    assert_eq!(result.total, Some((5, true)));
}

#[test]
fn a_search_nobody_waits_for_fails_as_a_cancelled_task() {
    let items = many();
    let signal = Signal::default();
    signal.stop();
    let bodies = [
        json!({"sort": [{"n": "asc"}]}),
        json!({"size": 0, "aggs": {"m": {"max": {"field": "n"}}}}),
    ];
    for body in bodies {
        let error = listening(&signal, || items.search(&body)).unwrap_err();
        let cause = error.detail.unwrap().cause.unwrap();
        assert_eq!(cause.kind, ErrorKind::TaskCancelledException);
    }
}

/// Once the hits are there, the rest is only counted: without the deleted ones, and no further than asked.
#[rstest]
#[case::every_one(json!({"track_total_hits": true}), Some((2900, true)))]
#[case::no_hits_kept(json!({"size": 0, "track_total_hits": true}), Some((2900, true)))]
#[case::up_to_a_limit(json!({"track_total_hits": 2000}), Some((2000, false)))]
#[case::as_many_as_there_are(json!({"track_total_hits": 2900}), Some((2900, true)))]
fn matches_with_one_score_are_counted(#[case] mut body: Value, #[case] total: Option<(u64, bool)>) {
    let items = many();
    // Deleted from amid the documents, so that every shard has some left out.
    for n in 1000..1100 {
        let id = n.to_string();
        let (_, shard) = items.engine.index_for("items", &id).unwrap();
        shard.write(&id, |_| Ok(Change::Delete)).unwrap();
    }
    items.engine.refresh("items").unwrap();
    body["query"] = json!({"constant_score": {"filter": {"match": {"t": "every"}}, "boost": 2}});

    let found = items.search(&body).unwrap();

    assert_eq!(found.total, total);
    assert_eq!(found.max_score, (body["size"] != 0).then(|| json!(2.0)));
}
