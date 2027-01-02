use rstest::rstest;
use serde_json::Map;

use super::*;

/// The node ids of [`copies`] are their zones too; the one of `x` has none.
fn zones(node: &str) -> Option<&'static BTreeMap<String, String>> {
    static ZONES: std::sync::LazyLock<BTreeMap<String, BTreeMap<String, String>>> =
        std::sync::LazyLock::new(|| {
            let zone = |zone: &str| BTreeMap::from([("zone".to_owned(), zone.to_owned())]);
            let mut nodes: BTreeMap<_, _> = ["a", "b", "c"]
                .map(|node| (node.to_owned(), zone(node)))
                .into();
            nodes.insert("x".to_owned(), BTreeMap::new());
            nodes
        });
    ZONES.get(node)
}

fn copies<'a>(nodes: &[&'a str]) -> Vec<Candidate<'a>> {
    let copy = |node: &&'a str| Candidate {
        node,
        primary: false,
        search: false,
    };
    nodes.iter().map(copy).collect()
}

/// Weights of `a`, `b` and `c`.
fn weighted(weights: [f64; 3]) -> Arc<Store> {
    let store = Arc::<Store>::default();
    let values = ["a", "b", "c"].map(str::to_owned).into_iter().zip(weights);
    let set = store.change(-1, "zone", values.collect(), |_| Ok(()));
    set.expect("the first version");
    store
}

fn settings(name: &str, value: &str) -> cluster_settings::Store {
    let settings = cluster_settings::Store::default();
    settings.set_transient(&Map::from_iter([(name.to_owned(), value.into())]));
    settings
}

/// How many of 100 searches read the copy on each of `nodes`.
fn spread(shares: &Shares, nodes: &[&str]) -> Vec<usize> {
    let mut read = vec![0; nodes.len()];
    for turn in 0..100 {
        let copy = shares.pick(&copies(nodes), zones, Pick::Any.point(0, turn));
        let at = nodes.iter().position(|node| copy.unwrap().node == *node);
        read[at.unwrap()] += 1;
    }
    read
}

#[rstest]
#[case::equal([1.0, 1.0, 1.0], [33, 33, 33])]
#[case::one_away([1.0, 1.0, 0.0], [50, 50, 0])]
#[case::negative_is_away([1.0, -1.0, 0.0], [100, 0, 0])]
#[case::a_quarter([1.0, 3.0, 0.0], [25, 75, 0])]
fn searches_follow_the_weights(#[case] weights: [f64; 3], #[case] expected: [usize; 3]) {
    let store = weighted(weights);
    let shares = Shares::of(&store, &cluster_settings::Store::default(), &Pick::Any);
    let read = spread(&shares.unwrap().unwrap(), &["a", "b", "c"]);
    for (read, expected) in read.iter().zip(expected) {
        assert!(read.abs_diff(expected) <= 2, "{read} for {expected}");
        assert_eq!(*read == 0, expected == 0);
    }
    assert_eq!(store.stats(), json!({"stats": {"fail_open_count": 0}}));
}

#[test]
fn a_node_without_the_attribute_has_the_default_weight() {
    let store = weighted([1.0, 1.0, 0.0]);
    let shares = Shares::of(&store, &settings(DEFAULT_WEIGHT, "3"), &Pick::Any);
    let read = spread(&shares.unwrap().unwrap(), &["a", "x"]);
    assert!(read[0].abs_diff(25) <= 2, "{read:?}");
}

/// The only copy is in the zone that is away.
#[test]
fn a_shard_is_read_despite_the_weights_unless_that_is_off() {
    let store = weighted([1.0, 1.0, 0.0]);
    let read = |settings: &cluster_settings::Store| {
        let shares = Shares::of(&store, settings, &Pick::Any).unwrap().unwrap();
        let copy = shares.pick(&copies(&["c"]), zones, 0.5);
        copy.map(|copy| copy.node.to_owned())
    };
    assert_eq!(read(&settings(FAIL_OPEN, "false")), None);
    assert_eq!(store.stats(), json!({"stats": {"fail_open_count": 0}}));
    assert_eq!(read(&settings(FAIL_OPEN, "true")).as_deref(), Some("c"));
    assert_eq!(store.stats(), json!({"stats": {"fail_open_count": 1}}));
    let shares = Shares::of(&store, &settings(FAIL_OPEN, "true"), &Pick::Any);
    assert_eq!(shares.unwrap().unwrap().pick(&[], zones, 0.5), None);
    assert_eq!(store.stats(), json!({"stats": {"fail_open_count": 1}}));
}

#[rstest]
#[case::none(Pick::Any, true)]
#[case::a_string(Pick::Custom("me".to_owned()), true)]
#[case::the_primary(Pick::Primary, false)]
#[case::this_node(Pick::Local, false)]
#[case::only_this_node(Pick::OnlyNodes(Vec::new()), false)]
fn the_weights_lead_searches_that_name_no_copy(#[case] pick: Pick, #[case] led: bool) {
    let settings = cluster_settings::Store::default();
    let shares = Shares::of(&weighted([1.0, 1.0, 0.0]), &settings, &pick);
    assert_eq!(shares.unwrap().is_some(), led);
}

#[rstest]
#[case::only(Pick::OnlyNodes(vec!["c".to_owned()]))]
#[case::preferred(Pick::PreferNodes(vec!["c".to_owned()]))]
fn a_preference_that_names_nodes_is_refused_unless_that_is_off(#[case] pick: Pick) {
    let store = weighted([1.0, 1.0, 0.0]);
    let refused = Shares::of(&store, &cluster_settings::Store::default(), &pick).unwrap_err();
    let kind = ErrorKind::PreferenceBasedSearchNotAllowedException;
    assert_eq!(refused.kind, kind);
    let shares = Shares::of(&store, &settings(STRICT_WEIGHTS, "false"), &pick);
    assert!(shares.unwrap().is_none());
    let none = Shares::of(&Arc::default(), &cluster_settings::Store::default(), &pick);
    assert!(none.unwrap().is_none());
}

#[test]
fn ignored_weights_lead_no_search() {
    let store = weighted([1.0, 1.0, 0.0]);
    let shares = Shares::of(&store, &settings(IGNORE_WEIGHTS, "true"), &Pick::Any);
    assert!(shares.unwrap().is_none());
}

#[test]
fn a_change_names_the_version_it_replaces_and_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::load(dir.path()).unwrap();
    assert_eq!(store.get(), Weights::default());
    assert_eq!(store.get().shown(), None);
    let half = BTreeMap::from([("a".to_owned(), 0.5)]);
    store.change(-1, "zone", half.clone(), |_| Ok(())).unwrap();

    let late = store.change(-1, "zone", half.clone(), |_| Ok(()));
    assert_eq!(
        late.unwrap_err().reason,
        "requested version is -1 but cluster weighted routing metadata is at a different version 0 "
    );
    let refused = store.change(0, "", BTreeMap::new(), |_| {
        Err(unsupported("no".to_owned()))
    });
    assert_eq!(refused.unwrap_err().reason, "no");

    let kept = Store::load(dir.path()).unwrap();
    assert_eq!(kept.get(), store.get());
    assert_eq!(kept.get().of("zone"), half);
    assert_eq!(kept.get().of("rack"), BTreeMap::new());
    assert_eq!(
        kept.get().shown().unwrap(),
        json!({"awareness": {"zone": {"a": 0.5}}, "_version": 0})
    );

    store.change(0, "", BTreeMap::new(), |_| Ok(())).unwrap();
    kept.reload().unwrap();
    assert_eq!(
        kept.get().shown().unwrap(),
        json!({"awareness": {}, "_version": 1})
    );
}

/// Not as if nothing was ever set.
#[test]
fn a_file_that_cannot_be_read_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(FILE)).unwrap();
    assert!(Store::load(dir.path()).is_err());
}

#[rstest]
#[case::none("a", 0.0, true)]
#[case::less_than_one("a", 0.9, true)]
#[case::some("a", 1.0, false)]
#[case::of_another("b", 0.0, false)]
fn a_node_with_no_weight_is_away(#[case] zone: &str, #[case] weight: f64, #[case] is_away: bool) {
    let weights = Weights {
        attribute: "zone".to_owned(),
        values: BTreeMap::from([("a".to_owned(), weight)]),
        version: 1,
    };

    let attributes = BTreeMap::from([("zone".to_owned(), zone.to_owned())]);

    assert_eq!(weights.is_away(&attributes), is_away);
}

#[rstest]
#[case::start(0.0, 1)]
#[case::where_one_ends(0.5, 3)]
#[case::end(1.0, 3)]
fn a_point_falls_on_a_share(#[case] point: f64, #[case] expected: usize) {
    let shares = [0.0, 1.0, 0.0, 1.0, 0.0];
    assert_eq!(at_point(&shares, point), Some(expected));
    assert_eq!(at_point(&[0.0, 0.0], point), None);
}
