use rstest::rstest;
use serde_json::{Value, json};

use super::{reduce::shown, *};
use crate::aggs::tests::kind_of;

fn agg(options: &Value) -> (Agg, Varied) {
    let mut body = json!({"field": "x"});
    let fields = body.as_object_mut().unwrap();
    fields.extend(options.as_object().unwrap().clone());
    let kind = kind_of(NAME, &body).unwrap();
    let AggKind::Varied(asked) = kind.clone() else {
        panic!("{kind:?}");
    };
    let agg = Agg {
        name: "x".into(),
        kind,
        source: crate::aggs::request::Source::default(),
        subs: Vec::new(),
        meta: None,
    };
    (agg, asked)
}

/// What a shard has after `values`.
fn found(agg: &Agg, asked: &Varied, values: &[f64]) -> Clusters {
    let mut found = Clusters::default();
    for value in values {
        let place = found.place(agg, asked, *value);
        found.all[place].bucket.count += 1;
        if found.all.len() >= asked.apart {
            found.settle(agg, asked);
        }
    }
    found
}

fn centres(found: &Clusters) -> Vec<(f64, u64)> {
    let row = |one: &Cluster| (one.centre, one.bucket.count);
    found.all.iter().map(row).collect()
}

/// A shard with room for four clusters puts its first four numbers into three.
#[rstest]
#[case::first_numbers(&[8.0, 1.0, 2.0], &[(8.0, 1), (1.0, 1), (2.0, 1)])]
#[case::sorted(&[8.0, 1.0, 2.0, 9.0], &[(1.5, 2), (8.5, 2)])]
#[case::near(&[8.0, 1.0, 2.0, 9.0, 3.0], &[(2.0, 3), (8.5, 2)])]
#[case::halfway(&[8.0, 1.0, 2.0, 9.0, 5.0], &[(1.5, 2), (22.0 / 3.0, 3)])]
#[case::far_above(&[8.0, 1.0, 2.0, 9.0, 30.0], &[(1.5, 2), (8.5, 2), (30.0, 1)])]
#[case::just_near_enough(&[8.0, 1.0, 2.0, 9.0, 22.5], &[(1.5, 2), (79.0 / 6.0, 3)])]
#[case::far_below(&[8.0, 1.0, 2.0, 9.0, -30.0], &[(-30.0, 1), (1.5, 2), (8.5, 2)])]
#[case::no_room_left(&[8.0, 1.0, 2.0, 9.0, 30.0, 90.0, 300.0], &[(1.5, 2), (8.5, 2), (30.0, 1), (195.0, 2)])]
fn a_number_goes_into_the_nearest_cluster_or_its_own(
    #[case] values: &[f64],
    #[case] expected: &[(f64, u64)],
) {
    let (agg, asked) = agg(&json!({"buckets": 2, "shard_size": 4, "initial_buffer": 4}));
    assert_eq!(centres(&found(&agg, &asked, values)), expected);
}

#[rstest]
#[case::below_all(-5.0, 0)]
#[case::at_one(2.0, 1)]
#[case::nearer_to_the_lower(2.9, 1)]
#[case::nearer_to_the_upper(3.1, 2)]
#[case::between_the_last(7.0, 3)]
#[case::above_all(99.0, 4)]
fn the_nearest_cluster_is_found(#[case] value: f64, #[case] expected: usize) {
    let (agg, asked) = agg(&json!({"buckets": 5}));
    let clusters = found(&agg, &asked, &[0.0, 2.0, 4.0, 8.0, 16.0]);
    assert_eq!(clusters.nearest(value), expected);
}

/// The nearest clusters of all shards become one bucket until there are few enough, and buckets do not overlap.
#[test]
fn shards_come_together() {
    let (agg, asked) = agg(&json!({"buckets": 2}));
    let mut all = Clusters::default();
    all.merge(found(&agg, &asked, &[1.0, 2.0, 10.0, 11.0]), &agg);
    all.merge(found(&agg, &asked, &[2.0, 3.0, 5.0, 12.0]), &agg);

    let rows: Vec<_> = shown(&agg, &asked, all)
        .into_iter()
        .map(|one| (one.min, one.key, one.max, one.bucket.count))
        .collect();

    assert_eq!(rows, [(1.0, 2.6, 5.0, 5), (10.0, 11.0, 12.0, 3)]);
}

#[rstest]
#[case::fits(json!({"buckets": 3, "shard_size": 4, "initial_buffer": 3}), None)]
#[case::few_numbers(json!({"buckets": 3, "initial_buffer": 2}), Some("initial_buffer must be at least buckets but was [2<3] for [x]"))]
#[case::few_clusters(json!({"buckets": 4, "shard_size": 5}), Some("3/4 of shard_size must be at least buckets but was [3<4] for [x]"))]
#[case::most(json!({"buckets": 65535, "initial_buffer": 65535}), None)]
#[case::too_many(json!({"buckets": 65536}), Some("buckets must be less than 65535"))]
fn the_options_go_together(#[case] options: Value, #[case] why: Option<&str>) {
    let refused = agg(&options).1.check("x").err().map(|error| error.reason);
    assert_eq!(refused.as_deref(), why);
}

/// `initial_buffer` follows from `shard_size`, and that from `buckets`.
#[rstest]
#[case::neither(json!({}), (500, 5000))]
#[case::buckets(json!({"buckets": 2}), (100, 1000))]
#[case::clusters(json!({"shard_size": 20}), (20, 200))]
#[case::at_most(json!({"shard_size": 6000}), (6000, 50_000))]
#[case::both(json!({"shard_size": 20, "initial_buffer": 30}), (20, 30))]
fn options_follow_from_each_other(#[case] options: Value, #[case] expected: (usize, usize)) {
    let (_, asked) = agg(&options);
    assert_eq!((asked.clusters, asked.apart), expected);
}
