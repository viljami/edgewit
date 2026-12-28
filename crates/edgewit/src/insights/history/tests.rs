use std::sync::{Arc, PoisonError};

use axum::http::Method;
use edgewit_core::{catalog::Catalog, engine::Engine};
use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

use super::{
    LOOKS, Looks, MAPPINGS, Metric, Node, day_of, delete_old, index_of, is_kept, read, write,
};
use crate::{
    insights::{
        self,
        settings::{self, Limits},
        tests::record,
        viewer::Viewer,
    },
    internal,
};

/// 2026-12-28T00:00:00Z.
const DAY: i64 = 1_798_416_000_000;

fn mappings() -> Value {
    serde_json::from_str(MAPPINGS).expect("JSON")
}

#[rstest]
#[case::morning(DAY, DAY)]
#[case::evening(DAY + 86_399_999, DAY)]
#[case::next_day(DAY + 86_400_000, DAY + 86_400_000)]
fn a_day_starts_at_midnight(#[case] millis: i64, #[case] start: i64) {
    assert_eq!(day_of(millis), start);
    assert_eq!(index_of(millis), index_of(start));
}

#[test]
fn an_index_has_the_name_that_opensearch_gives_it() {
    assert_eq!(index_of(DAY), "top_queries-2026.12.28-19111");
}

#[test]
fn only_an_index_of_top_searches_is_one() {
    let name = index_of(DAY);
    assert!(is_kept(&name, &mappings()), "{name}");
    assert!(!is_kept(&name, &json!({})));
    let day = name.rsplit_once('-').expect("a number").0;
    for other in [&format!("{day}-00000"), day, "top_queries-x", "a"] {
        assert!(!is_kept(other, &mappings()), "{other}");
    }
}

#[test]
fn old_indices_are_deleted_at_first_each_hour_and_when_the_days_change() {
    let mut looks = Looks { done: 0, days: 7 };
    assert_eq!(looks.next(7), Some(false));
    let hour: Vec<_> = (1..LOOKS).filter_map(|_| looks.next(7)).collect();
    assert_eq!(hour, [false; 0]);
    assert_eq!(looks.next(7), Some(false));
    assert_eq!(looks.next(3), Some(false));
    assert_eq!(looks.next(3), None);
    assert_eq!(looks.next(0), Some(true));
    assert_eq!(looks.next(0), None);
}

/// A node that can ask its own API, which lives as long as the router, and writes its top searches where `sink` says.
fn node(sink: &str) -> (Arc<Node>, Arc<axum::Router>, TempDir) {
    let dir = tempfile::tempdir().expect("data dir");
    let catalog = Arc::new(Catalog::open(dir.path()).expect("catalog"));
    let engine = Arc::new(Engine::new(catalog, dir.path(), 15 << 20));
    engine.recover().expect("recover");
    let node = Arc::new(Node::default());
    let api = Arc::new(crate::app_with(Arc::clone(&engine), Arc::clone(&node)));
    node.api.set(&api, engine);
    let set = json!({settings::SINK: sink});
    node.settings
        .set_transient(set.as_object().expect("an object"));
    (node, api, dir)
}

/// Gives `node` a search that took `latency` and nothing else, in the window before this one. Its id.
fn search_before(node: &Node, latency: u64) -> String {
    let mut record = record(latency, vec![]);
    let limits = Limits::of(&node.settings, Metric::Latency);
    record.at -= limits.window;
    let id = record.id.clone();
    let mut tops = node
        .insights
        .tops
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let [top, ..] = &mut *tops;
    top.turn(&limits, record.at);
    top.put(Metric::Latency, Arc::new(record), limits.size);
    drop(tops);
    id
}

/// The ids and the latencies of the searches that are kept in indices.
async fn kept(node: &Node, metric: Metric, id: Option<&str>) -> Vec<(String, u64)> {
    let times = (0, insights::now());
    let kept = read::top(node, &Viewer::Everything, metric, times, (id, true)).await;
    let shown = kept.iter().map(|one| {
        let id = one["id"].as_str().expect("an id").to_owned();
        (id, read::value(one, Metric::Latency))
    });
    shown.collect()
}

/// The ids that `GET /_insights/top_queries` shows for all times.
async fn shown(node: &Node, more: &str) -> Vec<String> {
    let api = node.api.get().map_err(|failed| failed.reason).expect("API");
    let times = "from=2026-01-01T00:00:00.000Z&to=2100-01-01T00:00:00.000Z";
    let path = format!("/_insights/top_queries?{times}{more}");
    let answer = internal::send(api, Method::GET, &path, None).await;
    let answer = answer.map_err(|failed| failed.reason).expect("an answer");
    let shown = answer["top_queries"].as_array().expect("a list").iter();
    shown
        .map(|one| one["id"].as_str().expect("an id").to_owned())
        .collect()
}

async fn refresh(node: &Node) {
    let api = node.api.get().map_err(|failed| failed.reason).expect("API");
    let done = internal::send(api, Method::POST, "/_refresh", None).await;
    done.map_err(|failed| failed.reason).expect("a refresh");
}

#[tokio::test]
async fn a_window_that_ended_is_written_and_read_until_it_is_too_old() {
    let (node, _api, _dir) = node("local_index");
    let low = search_before(&node, 3);
    let high = search_before(&node, 8);
    write(&node).await;
    write(&node).await;
    refresh(&node).await;
    let expected = [(high.clone(), 8), (low.clone(), 3)];
    assert_eq!(kept(&node, Metric::Latency, None).await, expected);
    assert_eq!(kept(&node, Metric::Cpu, None).await, []);
    let one = kept(&node, Metric::Cpu, Some(&low)).await;
    assert_eq!(one, [(low.clone(), 3)]);

    // Those of the last window are in memory too, and shown once.
    assert_eq!(shown(&node, "").await, [high.clone(), low.clone()]);
    assert_eq!(
        shown(&node, &format!("&id={low}")).await,
        std::slice::from_ref(&low)
    );
    *node.insights.tops.lock().expect("a lock") = Default::default();
    assert_eq!(shown(&node, "").await, [high.clone(), low.clone()]);

    let catalog = node.insights.catalog.get().expect("a catalog");
    let names = || -> Vec<String> { catalog.list().into_iter().map(|meta| meta.name).collect() };
    delete_old(&node, 0, false).await;
    assert_eq!(names(), [index_of(insights::now())]);
    delete_old(&node, -1, false).await;
    assert_eq!(names(), [""; 0]);
}

#[rstest]
#[case::nowhere("none")]
#[case::log("debug")]
#[tokio::test]
async fn no_index_is_made_unless_it_is_asked_for(#[case] sink: &str) {
    let (node, _api, _dir) = node(sink);
    search_before(&node, 3);
    write(&node).await;
    assert_eq!(node.insights.catalog.get().expect("a catalog").count(), 0);
}
