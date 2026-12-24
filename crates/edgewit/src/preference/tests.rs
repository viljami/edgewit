use rstest::rstest;

use super::*;

fn query(value: &str) -> Vec<(String, String)> {
    vec![("preference".to_owned(), value.to_owned())]
}

fn copies() -> Vec<Candidate<'static>> {
    vec![
        Candidate {
            node: "n1",
            primary: true,
            search: false,
        },
        Candidate {
            node: "n2",
            primary: false,
            search: false,
        },
        Candidate {
            node: "n3",
            primary: false,
            search: false,
        },
    ]
}

fn nodes(list: &[&str]) -> Vec<String> {
    list.iter().map(|node| (*node).to_owned()).collect()
}

#[rstest]
#[case::primary("_primary", None, Pick::Primary)]
#[case::primary_first("_primary_first", None, Pick::PrimaryFirst)]
#[case::replica("_replica", None, Pick::Replica)]
#[case::replica_first("_replica_first", None, Pick::ReplicaFirst)]
#[case::search("_search_replica", None, Pick::Search)]
#[case::local("_local", None, Pick::Local)]
#[case::only_local("_only_local", None, Pick::OnlyNodes(Vec::new()))]
#[case::only_nodes("_only_nodes:n1,n2", None, Pick::OnlyNodes(nodes(&["n1", "n2"])))]
#[case::prefer_nodes("_prefer_nodes:n3", None, Pick::PreferNodes(nodes(&["n3"])))]
#[case::custom("session-7", None, Pick::Custom("session-7".to_owned()))]
#[case::shards("_shards:0,2", Some(vec![0, 2]), Pick::Any)]
#[case::shards_and_local("_shards:1|_local", Some(vec![1]), Pick::Local)]
fn preferences_parse(#[case] value: &str, #[case] shards: Option<Vec<u32>>, #[case] copy: Pick) {
    assert_eq!(
        Preference::parse(&query(value)).unwrap(),
        Preference {
            shards,
            copy,
            routing: None,
        }
    );
}

#[test]
fn no_preference_reads_any_copy_of_every_shard() {
    assert_eq!(Preference::parse(&[]).unwrap(), Preference::default());
}

#[rstest]
#[case::unknown("_nearest", "no Preference for [_nearest]")]
#[case::bad_shard(
    "_shards:x",
    "Failed to parse int parameter [preference] with value [x]"
)]
fn bad_preferences_are_refused_as_opensearch_refuses_them(
    #[case] value: &str,
    #[case] reason: &str,
) {
    let error = Preference::parse(&query(value)).unwrap_err();
    let error = crate::error::OpenSearchError::from(error);
    assert_eq!(error.status(), axum::http::StatusCode::BAD_REQUEST);
    assert_eq!(error.cause()["reason"], reason);
}

fn picked(pick: &Pick, candidates: &[Candidate<'static>], turn: usize) -> Option<&'static str> {
    pick.pick(candidates, "n3", 0, turn).map(|copy| copy.node)
}

#[test]
fn any_copy_takes_each_in_turn() {
    let nodes: Vec<_> = (0..4)
        .map(|turn| picked(&Pick::Any, &copies(), turn))
        .collect();
    assert_eq!(nodes, [Some("n1"), Some("n2"), Some("n3"), Some("n1")]);
}

#[rstest]
#[case::primary(Pick::Primary, Some("n1"))]
#[case::primary_first(Pick::PrimaryFirst, Some("n1"))]
#[case::replica(Pick::Replica, Some("n3"))]
#[case::replica_first(Pick::ReplicaFirst, Some("n3"))]
#[case::local(Pick::Local, Some("n3"))]
#[case::only_local(Pick::OnlyNodes(Vec::new()), Some("n3"))]
#[case::only_nodes(Pick::OnlyNodes(nodes(&["n2"])), Some("n2"))]
#[case::only_missing_nodes(Pick::OnlyNodes(nodes(&["n9"])), None)]
#[case::prefer_nodes(Pick::PreferNodes(nodes(&["n1"])), Some("n1"))]
#[case::prefer_missing_nodes(Pick::PreferNodes(nodes(&["n9"])), Some("n2"))]
fn preferences_pick_their_copy(#[case] pick: Pick, #[case] node: Option<&str>) {
    assert_eq!(picked(&pick, &copies(), 1), node);
}

#[rstest]
#[case::primary(Pick::Primary, None)]
#[case::primary_first(Pick::PrimaryFirst, Some("n2"))]
#[case::replica_first(Pick::ReplicaFirst, Some("n2"))]
fn without_a_live_primary_only_fallbacks_read_a_replica(
    #[case] pick: Pick,
    #[case] node: Option<&str>,
) {
    assert_eq!(picked(&pick, &copies()[1..2], 0), node);
}

#[test]
fn without_replicas_a_replica_preference_reads_nothing() {
    assert_eq!(picked(&Pick::Replica, &copies()[..1], 0), None);
    assert_eq!(picked(&Pick::ReplicaFirst, &copies()[..1], 0), Some("n1"));
}

#[test]
fn a_custom_string_reads_the_same_copy_every_time() {
    let pick = Pick::Custom("session-7".to_owned());
    let first = picked(&pick, &copies(), 0);
    assert!(first.is_some());
    for turn in 1..10 {
        assert_eq!(picked(&pick, &copies(), turn), first);
    }
}

#[test]
fn a_copy_that_only_searches_is_asked_for_by_name() {
    let mut copies = copies();
    assert_eq!(Pick::Search.pick(&copies, "n1", 0, 0), None);
    copies[2].search = true;
    let picked = |pick: Pick, turn| pick.pick(&copies, "n1", 0, turn).map(|copy| copy.node);
    for turn in 0..3 {
        assert_eq!(picked(Pick::Search, turn), Some("n3"));
    }
    // As OpenSearch takes it for a replica.
    assert_eq!(
        [0, 1].map(|turn| picked(Pick::Replica, turn)),
        [Some("n2"), Some("n3")]
    );
}

#[test]
fn searches_that_name_no_copy_fill_the_copies_evenly() {
    let mut tenths = [0; 10];
    for turn in 0..1000 {
        let point = Pick::Any.point(0, turn);
        assert!((0.0..1.0).contains(&point), "{point}");
        tenths[format!("{point:.3}").as_bytes()[2] as usize - usize::from(b'0')] += 1;
    }
    assert!(
        tenths.iter().all(|count| (95..=105).contains(count)),
        "{tenths:?}"
    );
    // The shards of one search spread too.
    let (first, second) = (Pick::Any.point(0, 5), Pick::Any.point(1, 5));
    assert!((first - second).abs() > 0.3, "{first} {second}");
}

#[test]
fn a_custom_string_always_falls_on_the_same_point() {
    let point = |value: &str, shard, turn| Pick::Custom(value.to_owned()).point(shard, turn);
    assert!((point("me", 0, 1) - point("me", 0, 2)).abs() < f64::EPSILON);
    assert!((point("me", 0, 1) - point("you", 0, 1)).abs() > f64::EPSILON);
    assert!((point("me", 0, 1) - point("me", 1, 1)).abs() > f64::EPSILON);
}

/// Each turn, and each shard of a turn, is one step of the golden ratio further around the copies.
#[rstest]
#[case::first(0, 0, 0.0)]
#[case::next_turn(0, 1, 0.618)]
#[case::next_shard(1, 0, 0.618)]
#[case::shard_and_turn(1, 2, 0.854)]
fn a_search_falls_one_step_further(#[case] shard: u32, #[case] turn: usize, #[case] expected: f64) {
    let point = Pick::Any.point(shard, turn);
    assert!((point - expected).abs() < 0.001, "{point}");
}
