//! When a shard answers with what it found before.
//!
//! The switches are those of the whole process, so the tests take turns.

use std::{
    path::Path,
    sync::{Mutex, MutexGuard, PoisonError},
};

use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::{
    catalog::Catalog,
    engine::Engine,
    json_tree,
    mapping::Mappings,
    restrict::FieldRule,
    search::{SearchResult, query::Query, request, search},
    shard::Change,
};

static TURN: Mutex<()> = Mutex::new(());

/// The index `items` with three documents, while no other test has the switches.
struct Items {
    dir: tempfile::TempDir,
    engine: Engine,
    _turn: MutexGuard<'static, ()>,
}

fn engine(dir: &Path) -> Engine {
    let catalog = Arc::new(Catalog::open(dir).unwrap());
    let engine = Engine::new(catalog, dir, 15 << 20);
    engine.recover().unwrap();
    engine
}

impl Items {
    fn new(setting: Option<&str>) -> Self {
        let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        set(true, 0);
        shelf::set_limit(10 << 20);
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(dir.path());
        let mut meta = IndexMeta::new("items").unwrap();
        meta.mappings = Mappings::parse(&json!({"properties": {
            "at": {"type": "date"},
            "k": {"type": "keyword"},
            "n": {"type": "long"},
        }}))
        .unwrap();
        if let Some(setting) = setting {
            let settings = &mut meta.settings.without_effect;
            settings.insert(SETTING.to_owned(), setting.to_owned());
        }
        engine.catalog().create(meta).unwrap();
        let items = Self {
            dir,
            engine,
            _turn: turn,
        };
        for (id, k) in [("1", "a"), ("2", "b"), ("3", "a")] {
            items.put(id, k);
        }
        items.engine.refresh("items").unwrap();
        items
    }

    fn put(&self, id: &str, k: &str) {
        let (_, shard) = self.engine.index_for("items", id).unwrap();
        let source = json!({"k": k, "n": 1, "at": "2024-01-01"}).to_string();
        shard.write(id, |_| Ok(Change::Index(source))).unwrap();
    }

    fn search(&self, body: &Value, kept: Option<bool>) -> SearchResult {
        let node = json_tree::parse(&body.to_string()).unwrap();
        let mut request = request::search(Some(&node), None, None).unwrap();
        request.kept = kept;
        search(&self.engine.targets("items").unwrap(), &request).unwrap()
    }

    /// The hits and misses so far.
    fn counts(&self) -> (u64, u64) {
        let (_, shard) = self.engine.index_for("items", "1").unwrap();
        let counts = shard.answers.counts();
        (counts.hits, counts.misses)
    }
}

impl Drop for Items {
    fn drop(&mut self) {
        set(true, 0);
        assert!(self.dir.path().exists());
    }
}

#[test]
fn the_same_request_gets_the_same_answer_until_a_document_is_shown() {
    let items = Items::new(None);
    let body = json!({
        "size": 0,
        "query": {"term": {"k": "a"}},
        "aggs": {"by": {"terms": {"field": "k"}, "aggs": {"sum": {"sum": {"field": "n"}}}}}
    });
    let first = items.search(&body, None);
    assert_eq!(items.counts(), (0, 1));
    let again = items.search(&body, None);
    assert_eq!(items.counts(), (1, 1));
    assert_eq!(first.total, again.total);
    assert_eq!(first.aggregations, again.aggregations);
    assert_eq!(
        again.aggregations.unwrap()["by"]["buckets"][0]["sum"]["value"],
        2.0
    );

    // A write is seen after a refresh, and so is its effect here.
    items.put("4", "a");
    items.search(&body, None);
    assert_eq!(items.counts(), (2, 1));
    items.engine.refresh("items").unwrap();
    let newer = items.search(&body, None);
    assert_eq!(items.counts(), (2, 2));
    assert_eq!(
        newer.aggregations.unwrap()["by"]["buckets"][0]["doc_count"],
        3
    );
}

#[rstest]
#[case::another_query(json!({"size": 0, "query": {"term": {"k": "b"}}}))]
#[case::another_limit_of_the_count(json!({"size": 0, "track_total_hits": 1, "query": {"term": {"k": "a"}}}))]
#[case::an_aggregation(json!({"size": 0, "query": {"term": {"k": "a"}}, "aggs": {"x": {"max": {"field": "n"}}}}))]
fn another_request_gets_its_own_answer(#[case] other: Value) {
    let items = Items::new(None);
    items.search(&json!({"size": 0, "query": {"term": {"k": "a"}}}), None);
    items.search(&other, None);
    assert_eq!(items.counts(), (0, 2));
}

/// Hits are kept when the request says so, or when the node keeps that many.
#[rstest]
#[case::hits(None, None, 0, 2, (0, 0))]
#[case::hits_when_asked(Some(true), None, 0, 2, (1, 1))]
#[case::as_many_as_the_node_keeps(None, None, 2, 2, (1, 1))]
#[case::more_than_the_node_keeps(None, None, 1, 2, (0, 0))]
#[case::not_when_asked(Some(false), None, 0, 0, (0, 0))]
#[case::not_in_this_index(None, Some("false"), 0, 0, (0, 0))]
#[case::in_this_index(None, Some("true"), 0, 0, (1, 1))]
#[case::the_request_goes_first(Some(true), Some("false"), 0, 0, (1, 1))]
fn who_decides(
    #[case] asks: Option<bool>,
    #[case] setting: Option<&str>,
    #[case] most: u64,
    #[case] size: u64,
    #[case] counts: (u64, u64),
) {
    let items = Items::new(setting);
    set(true, most);
    let body = json!({"size": size, "sort": ["_doc"], "query": {"term": {"k": "a"}}});
    let ids = |found: SearchResult| -> Vec<Value> {
        found.hits.iter().map(|hit| hit["_id"].clone()).collect()
    };
    let first = ids(items.search(&body, asks));
    assert_eq!(ids(items.search(&body, asks)), first);
    assert_eq!(first.len() as u64, size);
    assert_eq!(items.counts(), counts);
}

/// Limits, such as that of `top_hits`, are settings of the index.
#[test]
fn an_answer_is_for_the_settings_it_was_found_with() {
    let items = Items::new(None);
    let targets = items.engine.targets("items").unwrap();
    let (mut meta, shard) = targets[0].clone();
    let query = Query::MatchAll { boost: 1.0 };
    let ask = |meta: &IndexMeta, found| count((meta, &*shard), &query, || Ok(found)).unwrap();
    assert_eq!((ask(&meta, 1), ask(&meta, 2)), (1, 1));
    meta.settings.limits.max_result_window = Some(7);
    assert_eq!((ask(&meta, 3), ask(&meta, 4)), (3, 3));
    // Settings that come back are others again.
    assert_eq!(ask(&targets[0].0, 5), 5);
}

#[test]
fn a_node_that_keeps_nothing_forgets_what_it_had() {
    let items = Items::new(None);
    let body = json!({"size": 0});
    items.search(&body, None);
    set(true, 5);
    items.search(&body, None);
    assert_eq!(items.counts(), (1, 1), "another setting changed");
    set(false, 0);
    items.search(&body, Some(true));
    assert_eq!(items.counts(), (1, 1));
    set(true, 0);
    items.search(&body, None);
    assert_eq!(items.counts(), (1, 2));
}

#[test]
fn a_node_without_room_keeps_nothing() {
    let items = Items::new(None);
    shelf::set_limit(10);
    let body = json!({"size": 0});
    items.search(&body, None);
    items.search(&body, None);
    assert_eq!(items.counts(), (0, 2));
}

/// A query that the cluster's settings refuse now has no answer, though it had one before.
#[test]
fn a_limit_of_the_node_is_a_part_of_the_question() {
    let items = Items::new(None);
    let body = json!({"size": 0});
    items.search(&body, None);
    let before = query_string::size::node();
    query_string::size::set(query_string::size::Limits {
        depth: before.depth + 1,
        ..before
    });
    items.search(&body, None);
    query_string::size::set(before);
    assert_eq!(items.counts(), (0, 2));
    items.search(&body, None);
    assert_eq!(items.counts(), (1, 2));
}

/// What depends on the time or on chance is right only once: it is looked for, and not kept.
#[rstest]
#[case::now(json!({"range": {"at": {"lt": "now"}}}), false)]
#[case::a_date(json!({"range": {"at": {"lt": "2025-01-01"}}}), true)]
#[case::chance(json!({"function_score": {"random_score": {}}}), false)]
#[case::the_same_chance(json!({"function_score": {"random_score": {"seed": 1, "field": "_seq_no"}}}), true)]
#[case::decay_from_now(json!({"function_score": {"gauss": {"at": {"scale": "1d"}}}}), false)]
#[case::decay_from_a_date(json!({"function_score": {"gauss": {"at": {"origin": "2024-01-01", "scale": "1d"}}}}), true)]
fn what_changes_by_itself_is_not_kept(#[case] query: Value, #[case] is_kept: bool) {
    let items = Items::new(None);
    let body = json!({"size": 0, "query": query});
    items.search(&body, None);
    items.search(&body, None);
    assert_eq!(items.counts().0 == 1, is_kept, "{:?}", items.counts());
}

#[test]
fn a_user_who_sees_a_part_gets_nothing_that_was_kept() {
    let items = Items::new(None);
    let targets = items.engine.targets("items").unwrap();
    let (mut meta, _) = targets[0].clone();
    assert!(is_open(&meta, None, 0));
    meta.shown_fields = Some(Arc::new(FieldRule::new(&[vec!["k".to_owned()]])));
    assert!(!is_open(&meta, Some(true), 0));
}

#[test]
fn counts_are_kept_apart_from_searches() {
    let items = Items::new(None);
    let targets = items.engine.targets("items").unwrap();
    let (meta, shard) = &targets[0];
    let query = Query::MatchAll { boost: 1.0 };
    let count = |found| count((meta, shard), &query, || Ok(found)).unwrap();
    assert_eq!((count(7), count(8)), (7, 7));
    assert_eq!(items.counts(), (1, 1));
    assert!(
        super::count((meta, shard), &Query::MatchNone, || {
            Err(IndexError::recovering())
        })
        .is_err()
    );
    // What fails has found nothing.
    assert_eq!(items.counts(), (1, 1));
}
