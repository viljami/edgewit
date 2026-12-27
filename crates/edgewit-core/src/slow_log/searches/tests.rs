use std::{sync::Arc, time::Duration};

use rstest::{fixture, rstest};
use serde_json::{Value, json};
use tempfile::TempDir;
use tracing::Level;

use super::{Asked, Line, Phase, Times};
use crate::{
    catalog::Catalog,
    engine::{Engine, index_from},
    search::{Target, request::SearchRequest},
};

/// Index `plain` with one shard and no slow log, and `slow` with two shards, whose log takes everything over 1 ms.
struct Indices {
    _dir: TempDir,
    engine: Engine,
}

impl Indices {
    fn targets(&self, names: &str) -> Vec<Target> {
        self.engine.targets(names).unwrap()
    }
}

#[fixture]
fn indices() -> Indices {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        Arc::new(Catalog::open(dir.path()).unwrap()),
        dir.path(),
        15 << 20,
    );
    engine.recover().unwrap();
    let slow = json!({"settings": {
        "number_of_shards": 2,
        "search.slowlog.threshold": {"query.warn": "1ms", "fetch.info": "1ms"},
    }});
    for (name, body) in [("plain", json!({})), ("slow", slow)] {
        let meta = index_from(name, body.to_string().as_bytes()).unwrap();
        engine.catalog().create(meta).unwrap();
    }
    Indices { _dir: dir, engine }
}

fn request(targets: &[Target], id: Option<&str>) -> SearchRequest {
    let body = br#"{ "query": {} }"#;
    SearchRequest {
        asked: Asked::of(targets, body, id.map(str::to_owned)),
        ..SearchRequest::default()
    }
}

#[rstest]
#[case::no_log("plain", None)]
#[case::one_of_them("*", Some("a b"))]
fn a_search_is_described_when_an_index_has_a_log(
    indices: Indices,
    #[case] names: &str,
    #[case] id: Option<&str>,
) {
    let request = request(&indices.targets(names), id);
    let expected = id.map(|id| {
        Arc::new(Asked {
            source: r#"{"query":{}}"#.to_owned(),
            id: Some(id.to_owned()),
        })
    });
    assert_eq!(request.asked, expected);
}

/// What the lines say after the times: matches, groups, type, shards, body and the client's name for it.
#[rstest]
#[case::plain(
    json!({}),
    "total_hits[7 hits], stats[], search_type[QUERY_THEN_FETCH], total_shards[3], source[{\"query\":{}}], id[]"
)]
#[case::more_than_counted(
    json!({"track": 5}),
    "total_hits[5+ hits], stats[], search_type[QUERY_THEN_FETCH], total_shards[3], source[{\"query\":{}}], id[]"
)]
#[case::not_counted(
    json!({"track": null}),
    "total_hits[-1], stats[], search_type[QUERY_THEN_FETCH], total_shards[3], source[{\"query\":{}}], id[]"
)]
#[case::named(
    json!({"id": "me", "stats": ["a", "b"], "dfs": true}),
    "total_hits[7 hits], stats[a,b], search_type[DFS_QUERY_THEN_FETCH], total_shards[3], source[{\"query\":{}}], \
     id[me]"
)]
fn a_line_tells_what_was_asked(indices: Indices, #[case] with: Value, #[case] rest: &str) {
    let targets = indices.targets("*");
    let mut request = request(&targets, with["id"].as_str());
    if let Some(track) = with.get("track") {
        request.track_total_hits = track.as_u64();
    }
    let groups = with["stats"].as_array().into_iter().flatten();
    request.stats = groups
        .map(|name| name.as_str().unwrap().to_owned())
        .collect();
    request.dfs = with["dfs"] == true;
    let times = Times {
        targets: &targets,
        request: &request,
        totals: vec![9, 8, 7],
    };
    let line = times.line(Phase::Query, 2, Duration::from_millis(2));
    let expected = format!("[slow][1] took[2ms], took_millis[2], {rest}");
    assert_eq!(line, Some(Line::new(Phase::Query, Level::WARN, &expected)));
}

#[rstest]
fn an_index_without_a_log_and_a_fast_search_have_no_line(indices: Indices) {
    let targets = indices.targets("*");
    let request = request(&targets, None);
    let times = Times {
        targets: &targets,
        request: &request,
        totals: vec![1, 1, 1],
    };
    let slow = Duration::from_secs(1);
    assert_eq!(times.line(Phase::Query, 0, slow), None);
    assert_eq!(times.line(Phase::Query, 1, Duration::from_millis(1)), None);
    let fetched = times.line(Phase::Fetch, 1, slow).unwrap();
    assert_eq!((fetched.phase, fetched.level), (Phase::Fetch, Level::INFO));
    let unasked = SearchRequest::default();
    let times = Times {
        request: &unasked,
        ..times
    };
    assert_eq!(times.line(Phase::Query, 1, slow), None);
}

/// Each target has the part of the time that its hits are of all hits.
#[rstest]
fn the_time_of_reading_hits_is_shared(indices: Indices) {
    let targets = indices.targets("*");
    let shared = super::shared(Duration::from_millis(40), targets.len(), [2, 1, 2, 2]);
    let ms = |ms| Duration::from_millis(ms);
    assert_eq!(shared, [(1, ms(10)), (2, ms(30))]);
    assert!(super::shared(ms(40), 3, []).is_empty());
}
