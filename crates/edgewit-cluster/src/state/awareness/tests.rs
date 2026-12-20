use std::collections::BTreeMap;

use rstest::rstest;

use super::{Awareness, Placing, Spread, is_setting};
use crate::state::{ClusterState, Command, Copies, IndexShards, Member, Metadata};

fn awareness(settings: &[(&str, &str)]) -> Awareness {
    Awareness::from_settings(settings.iter().map(|(key, value)| (*key, *value)))
}

#[rstest]
#[case::comma_separated("zone, rack", &["zone", "rack"])]
#[case::json_array(r#"["zone","rack"]"#, &["zone", "rack"])]
#[case::empty("", &[])]
fn attributes_are_a_list(#[case] value: &str, #[case] expected: &[&str]) {
    let set = awareness(&[("cluster.routing.allocation.awareness.attributes", value)]);
    assert_eq!(set.attributes, expected);
}

#[test]
fn forced_values_are_kept_by_attribute() {
    let set = awareness(&[
        ("cluster.routing.allocation.awareness.attributes", "zone"),
        (
            "cluster.routing.allocation.awareness.force.zone.values",
            "a,b",
        ),
        ("cluster.routing.allocation.awareness.force.rack.values", ""),
        ("cluster.routing.allocation.exclude._name", "n1"),
    ]);
    assert_eq!(
        set.force,
        BTreeMap::from([("zone".to_owned(), vec!["a".to_owned(), "b".to_owned()])])
    );
}

#[rstest]
#[case::attributes("cluster.routing.allocation.awareness.attributes", true)]
#[case::forced_values("cluster.routing.allocation.awareness.force.zone.values", true)]
#[case::forced_without_values("cluster.routing.allocation.awareness.force.zone", false)]
#[case::forced_without_attribute("cluster.routing.allocation.awareness.force..values", false)]
#[case::other("cluster.routing.allocation.awareness.balance", false)]
fn awareness_settings_are_known(#[case] name: &str, #[case] known: bool) {
    assert_eq!(is_setting(name), known);
}

/// Data nodes running 3.19 in the given zones (`None` for no zone), with index `u1` of one replica.
fn state(zones: &[(&str, Option<&str>)], set: Awareness, version: &str) -> ClusterState {
    let mut state = ClusterState::default();
    for (at, (id, zone)) in (1..).zip(zones) {
        let member = Member {
            id: (*id).to_owned(),
            name: (*id).to_owned(),
            roles: vec!["data".to_owned()],
            version: version.to_owned(),
            attributes: zone
                .iter()
                .map(|zone| ("zone".to_owned(), (*zone).to_owned()))
                .collect(),
            ..Member::default()
        };
        state.apply(&Command::Join(member), at);
    }
    let index = IndexShards {
        name: "logs".to_owned(),
        shards: 1,
        replicas: 1,
        ..IndexShards::default()
    };
    state.metadata = Metadata {
        indices: BTreeMap::from([("u1".to_owned(), index)]),
        awareness: set,
        ..Metadata::default()
    };
    state
}

fn zone_aware(forced: &str) -> Awareness {
    awareness(&[
        ("cluster.routing.allocation.awareness.attributes", "zone"),
        (
            "cluster.routing.allocation.awareness.force.zone.values",
            forced,
        ),
    ])
}

fn primary_on(node: &str) -> Copies {
    Copies {
        primary: Some(node.to_owned()),
        ..Copies::default()
    }
}

#[rstest]
#[case::other_zone("c", true)]
#[case::same_zone("b", false)]
#[case::no_zone("d", false)]
fn a_replica_goes_to_another_zone(#[case] node: &str, #[case] allowed: bool) {
    let zones = [
        ("a", Some("z1")),
        ("b", Some("z1")),
        ("c", Some("z2")),
        ("d", None),
    ];
    let state = state(&zones, zone_aware(""), "3.19.0");
    let spread = Spread::new(&state, state.members.keys());
    let copies = primary_on("a");
    assert_eq!(
        spread.allows(&"u1".to_owned(), &copies, &node.to_owned(), Placing::New),
        allowed
    );
}

#[rstest]
#[case::forced_zone_counts("z1,z2", false)]
#[case::no_forced_zone("", true)]
fn a_forced_zone_that_is_down_keeps_its_share(#[case] forced: &str, #[case] allowed: bool) {
    let zones = [("a", Some("z1")), ("b", Some("z1"))];
    let state = state(&zones, zone_aware(forced), "3.19.0");
    let spread = Spread::new(&state, state.members.keys());
    let copies = primary_on("a");
    assert_eq!(
        spread.allows(&"u1".to_owned(), &copies, &"b".to_owned(), Placing::New),
        allowed
    );
}

#[test]
fn a_copy_moving_within_its_zone_keeps_its_share() {
    let zones = [("a", Some("z1")), ("b", Some("z2")), ("c", Some("z2"))];
    let state = state(&zones, zone_aware(""), "3.19.0");
    let spread = Spread::new(&state, state.members.keys());
    let copies = Copies {
        replicas: vec!["b".to_owned()],
        ..primary_on("a")
    };
    let (uuid, b, c) = ("u1".to_owned(), "b".to_owned(), "c".to_owned());
    assert!(spread.allows(&uuid, &copies, &c, Placing::From(&b)));
    assert!(!spread.allows(&uuid, &copies, &c, Placing::New));
    assert!(
        spread.allows(&uuid, &copies, &b, Placing::Stays),
        "the replica may stay"
    );
}

#[test]
fn awareness_waits_for_every_member_to_run_it() {
    let zones = [("a", Some("z1")), ("b", Some("z1"))];
    let state = state(&zones, zone_aware("z1,z2"), "3.18.0");
    let spread = Spread::new(&state, state.members.keys());
    assert!(spread.allows(
        &"u1".to_owned(),
        &primary_on("a"),
        &"b".to_owned(),
        Placing::New
    ));
}
