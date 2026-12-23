use rstest::rstest;

use super::*;

fn load(millis: u64, queue: usize) -> Load {
    Load {
        service: Duration::from_millis(millis),
        queue,
    }
}

/// What a node knows that saw each of `nodes` answer once.
fn known(nodes: &[(&str, Load)]) -> Arc<Adaptive> {
    let adaptive = Arc::<Adaptive>::default();
    for (node, load) in nodes {
        adaptive.ask(node, 1).answered(Some(*load));
    }
    adaptive
}

fn averages(adaptive: &Adaptive, node: &str) -> Averages {
    adaptive.lock()[node].averages.unwrap()
}

/// A node that OpenSearch 3.10.1's `_nodes/stats` ranks 10.4 while it is idle.
#[rstest]
#[case::idle(0.0, 0, 1, 10.0)]
#[case::two_searches_wait(2.0, 0, 1, 10.0 + 26.0 * 2.5)]
#[case::one_under_way_from_each_of_three_nodes(0.0, 1, 3, 10.0 + 63.0 * 2.5)]
fn a_rank_grows_with_the_searches_that_wait(
    #[case] queue: f64,
    #[case] outgoing: usize,
    #[case] clients: usize,
    #[case] expected: f64,
) {
    let averages = Averages {
        queue,
        service: 2.5,
        response: 10.0,
    };
    let rank = averages.rank(outgoing, clients);
    assert!((rank - expected).abs() < 1e-9, "{rank}");
}

#[test]
fn a_node_nothing_is_known_about_comes_first_then_the_fastest() {
    let adaptive = known(&[("slow", load(90, 0)), ("fast", load(10, 0))]);
    let mut ranks = adaptive.ranks(1);
    assert_eq!(ranks.best(&["slow", "fast", "new"]), Some(2));
    assert_eq!(ranks.best(&["slow", "fast"]), Some(1));
    assert_eq!(ranks.best(&[]), None);
}

/// A node that hangs would otherwise get every search until it is known to be gone.
#[test]
fn a_node_that_has_not_answered_yet_waits() {
    let adaptive = known(&[("slow", load(90, 5))]);
    let under_way = adaptive.ask("new", 1);
    assert_eq!(adaptive.ranks(1).best(&["new", "slow"]), Some(1));
    assert_eq!(adaptive.ranks(1).best(&["new"]), Some(0));
    drop(under_way);
    let mut ranks = adaptive.ranks(1);
    assert_eq!(ranks.best(&["new", "slow"]), Some(0));
    assert_eq!(ranks.best(&["new", "slow"]), Some(1));
}

#[test]
fn a_search_spreads_its_shards_over_nodes_as_fast() {
    let adaptive = known(&[("a", load(20, 0)), ("b", load(20, 0))]);
    let mut ranks = adaptive.ranks(1);
    let mut asked: Vec<_> = (0..4).map(|_| ranks.best(&["a", "b"]).unwrap()).collect();
    asked.sort_unstable();
    assert_eq!(asked, [0, 0, 1, 1]);
}

#[test]
fn a_node_that_is_busy_with_others_waits() {
    let adaptive = known(&[("a", load(20, 0)), ("b", load(20, 0))]);
    let under_way = adaptive.ask("a", 1);
    assert_eq!(adaptive.ranks(1).best(&["a", "b"]), Some(1));
    drop(under_way);
    assert_eq!(adaptive.lock()["a"].outgoing, 0);
}

#[test]
fn a_loser_moves_halfway_to_the_winner() {
    let adaptive = known(&[("slow", load(90, 8)), ("fast", load(10, 0))]);
    let (slow, fast) = (averages(&adaptive, "slow"), averages(&adaptive, "fast"));
    assert_eq!(adaptive.ranks(1).best(&["slow", "fast"]), Some(1));
    assert_eq!(averages(&adaptive, "fast"), fast);
    assert_eq!(averages(&adaptive, "slow"), slow.zip(fast, f64::midpoint));
}

#[test]
fn an_answer_counts_a_third_and_is_shared_by_its_shards() {
    let adaptive = known(&[("a", load(100, 10))]);
    adaptive.ask("a", 2).answered(Some(load(400, 0)));
    let averages = averages(&adaptive, "a");
    // 100 ms, then 200 ms for a shard.
    assert!((averages.service - 130.0).abs() < 1e-6, "{averages:?}");
    assert!((averages.queue - 7.0).abs() < 1e-6, "{averages:?}");
    assert!((averages.response - 130.0).abs() < 1e-6, "{averages:?}");
}

/// A node of an older release, which must not stay unknown: it would get every search.
#[test]
fn a_node_that_says_nothing_is_known_once_it_answers() {
    let adaptive = known(&[("new", load(0, 0))]);
    let asking = adaptive.ask("old", 1);
    std::thread::sleep(Duration::from_millis(5));
    asking.answered(None);
    let old = averages(&adaptive, "old");
    assert!(old.service >= 5.0 && old.queue < 0.1, "{old:?}");
    assert_eq!(adaptive.ranks(1).best(&["old", "new"]), Some(1));
}

#[test]
fn a_load_is_read_as_it_was_written() {
    let mut headers = HeaderMap::new();
    assert_eq!(Load::read(&headers), None);
    load(3, 7).write(&mut headers);
    assert_eq!(headers[&HEADER], "3000000,7");
    assert_eq!(Load::read(&headers), Some(load(3, 7)));
    headers.insert(HEADER, HeaderValue::from_static("soon"));
    assert_eq!(Load::read(&headers), None);
}

#[test]
fn the_statistics_show_the_nodes_that_answered() {
    let adaptive = known(&[("a", load(20, 3))]);
    let _under_way = (adaptive.ask("a", 1), adaptive.ask("b", 1));
    assert_eq!(
        adaptive.stats(),
        json!({"a": {
            "outgoing_searches": 1,
            "avg_queue_size": 3,
            "avg_service_time_ns": 20_000_000,
            "avg_response_time_ns": 20_000_000,
            "rank": "2500.0",
        }})
    );
}
