use std::time::Duration;

use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    mapping::Mappings,
    search::request,
    shard::{Change, Decide},
};

const DOCUMENTS: i64 = 20;

/// An index of two shards with a document for each number below [`DOCUMENTS`], each named after its number.
fn numbers() -> (tempfile::TempDir, Engine) {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("docs").unwrap();
    let mapping = json!({"properties": {"n": {"type": "integer"}, "t": {"type": "text"}}});
    meta.mappings = Mappings::parse(&mapping).unwrap();
    meta.settings.number_of_shards = 2;
    engine.catalog().create(meta).unwrap();
    let (targets, _) = engine.search_targets("docs").unwrap();
    for n in 0..DOCUMENTS {
        let decide: Decide<'_> =
            Box::new(move |_| Ok(Change::Index(json!({"n": n, "t": "a"}).to_string())));
        let shard = usize::from(n % 3 == 0);
        let written = targets[shard].1.write_batch(vec![(n.to_string(), decide)]);
        assert!(written[0].is_ok());
    }
    engine.refresh("docs").unwrap();
    (dir, engine)
}

fn search(body: &Value) -> SearchRequest {
    let node = request::body(body.to_string().as_bytes()).unwrap();
    request::search(node.as_ref(), None, None).unwrap()
}

/// The numbers of the documents that the first `limit` matches of `body` are, in order of their numbers.
fn read(engine: &Engine, body: &Value, limit: u64) -> Vec<i64> {
    let (targets, filters) = engine.search_targets("docs").unwrap();
    let request = search(body);
    let pick = Pick {
        targets: &targets,
        request: &request,
        filters: &filters,
    };
    let reads = Reads::new(pick, limit).unwrap().unwrap();
    let mut found = Vec::new();
    for matches in reads {
        for batch in matches
            .unwrap()
            .batches(3, |(id, _)| id.parse::<i64>().unwrap())
        {
            found.extend(batch.unwrap());
        }
    }
    found.sort_unstable();
    found
}

#[rstest]
#[case::the_last_by_a_sort(json!({"sort": [{"n": "desc"}]}), 4, &[16, 17, 18, 19])]
#[case::the_first_by_a_sort(json!({"sort": "n"}), 3, &[0, 1, 2])]
#[case::a_sort_of_what_a_query_finds(
    json!({"query": {"range": {"n": {"lt": 10}}}, "sort": [{"n": "desc"}]}), 2, &[8, 9],
)]
#[case::what_a_post_filter_leaves(json!({"post_filter": {"terms": {"n": [3, 4]}}}), 9, &[3, 4])]
#[case::what_scores_enough(json!({"min_score": 2}), 9, &[])]
#[case::none(json!({"sort": "n"}), 0, &[])]
fn a_request_takes_the_matches_its_search_means(
    #[case] body: Value,
    #[case] limit: u64,
    #[case] taken: &[i64],
) {
    let (_dir, engine) = numbers();

    assert_eq!(read(&engine, &body, limit), taken);
}

#[rstest]
#[case::every_match(json!({}), u64::MAX, 20)]
#[case::up_to_a_limit(json!({}), 13, 13)]
#[case::every_match_in_an_order(json!({"sort": "n"}), u64::MAX, 20)]
#[case::on_each_shard(json!({"terminate_after": 2}), u64::MAX, 4)]
#[case::on_each_shard_up_to_a_limit(json!({"terminate_after": 2}), 3, 3)]
fn a_request_takes_as_many_as_it_may(
    #[case] body: Value,
    #[case] limit: u64,
    #[case] taken: usize,
) {
    let (_dir, engine) = numbers();

    assert_eq!(read(&engine, &body, limit).len(), taken);
}

#[test]
fn slices_share_the_matches() {
    let (_dir, engine) = numbers();
    let slice = |id| read(&engine, &json!({"slice": {"id": id, "max": 2}}), u64::MAX);

    let (first, second) = (slice(0), slice(1));

    assert!(!first.is_empty() && !second.is_empty());
    let mut both = [first, second].concat();
    both.sort_unstable();
    assert_eq!(both, (0..DOCUMENTS).collect::<Vec<_>>());
}

#[test]
fn a_sort_that_cannot_be_is_refused_also_when_every_match_is_taken() {
    let (_dir, engine) = numbers();
    let (targets, filters) = engine.search_targets("docs").unwrap();
    let request = search(&json!({"sort": "nope"}));
    let pick = Pick {
        targets: &targets,
        request: &request,
        filters: &filters,
    };

    let refused = pick.matches(u64::MAX).err().unwrap();

    assert_eq!(
        refused.detail.unwrap().cause.unwrap().reason,
        "No mapping found for [nope] in order to sort on"
    );
}

#[test]
fn a_search_past_its_timeout_takes_nothing() {
    let (_dir, engine) = numbers();
    let (targets, filters) = engine.search_targets("docs").unwrap();
    let request = SearchRequest {
        timeout: Some(Duration::ZERO),
        ..SearchRequest::default()
    };
    let pick = Pick {
        targets: &targets,
        request: &request,
        filters: &filters,
    };

    assert!(Reads::new(pick, u64::MAX).unwrap().is_none());
    assert!(pick.first(5).unwrap().timed_out);
}

/// Each shard stands for a node.
#[rstest]
#[case::by_a_sort(json!({"sort": [{"n": "desc"}]}), 5, &[3, 2])]
#[case::in_no_order(json!({}), 15, &[13, 2])]
#[case::fewer_than_the_limit(json!({"query": {"range": {"n": {"lt": 4}}}}), 15, &[2, 2])]
#[case::one_of_each_shard(json!({"terminate_after": 1}), 5, &[1, 1])]
fn nodes_share_a_limit(#[case] body: Value, #[case] limit: u64, #[case] shared: &[u64]) {
    let (_dir, engine) = numbers();
    let (targets, filters) = engine.search_targets("docs").unwrap();
    let request = search(&body);
    let nodes = targets.chunks(1).map(|targets| {
        let pick = Pick {
            targets,
            request: &request,
            filters: &filters,
        };
        pick.first(limit).unwrap()
    });

    assert_eq!(shares(&nodes.collect::<Vec<_>>(), limit), shared);
}

#[test]
fn a_node_without_shards_takes_nothing_of_a_sorted_limit() {
    let order = Order {
        descending: false,
        missing_first: false,
    };
    let empty = First {
        keys: Some(Vec::new()),
        ..First::default()
    };
    let other = First {
        total: 2,
        keys: Some(vec![vec![Key::Long(1)], vec![Key::Long(2)]]),
        orders: vec![order],
        timed_out: false,
    };

    assert_eq!(shares(&[empty, other], 1), [0, 1]);
}
