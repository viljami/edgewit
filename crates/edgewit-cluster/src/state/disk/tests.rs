use std::collections::BTreeMap;

use rstest::rstest;

use super::{DiskUsage, Level, Thresholds, Watermark};
use crate::state::{ClusterState, Command, CopyOf, IndexShards, Member, Metadata};

#[rstest]
#[case::percent("85%", Some(Watermark::UsedPpm(850_000)))]
#[case::fraction_of_a_percent("85.5%", Some(Watermark::UsedPpm(855_000)))]
#[case::ratio("0.85", Some(Watermark::UsedPpm(850_000)))]
#[case::whole_disk("100%", Some(Watermark::UsedPpm(1_000_000)))]
#[case::none_used("0%", Some(Watermark::UsedPpm(0)))]
#[case::bytes("50gb", Some(Watermark::FreeBytes(53_687_091_200)))]
#[case::over_a_hundred("101%", None)]
#[case::ratio_over_one("1.5", None)]
#[case::no_unit("10", None)]
#[case::words("lots", None)]
#[case::empty("", None)]
fn watermarks_parse_as_shares_then_byte_sizes(
    #[case] text: &str,
    #[case] expected: Option<Watermark>,
) {
    assert_eq!(Watermark::parse(text), expected);
}

#[rstest]
#[case::defaults("85%", "90%", "95%", None)]
#[case::equal("90%", "90%", "90%", None)]
#[case::bytes("100gb", "50gb", "10gb", None)]
#[case::low_over_high(
    "95%",
    "90%",
    "99%",
    Some("low disk watermark [95%] more than high disk watermark [90%]")
)]
#[case::high_over_flood(
    "85%",
    "96%",
    "95%",
    Some("high disk watermark [96%] more than flood stage disk watermark [95%]")
)]
#[case::low_under_high_bytes(
    "10gb",
    "50gb",
    "1gb",
    Some("low disk watermark [10gb] less than high disk watermark [50gb]")
)]
#[case::mixed(
    "85%",
    "50gb",
    "95%",
    Some(
        "unable to consistently parse [cluster.routing.allocation.disk.watermark.low=85%], \
         [cluster.routing.allocation.disk.watermark.high=50gb], and \
         [cluster.routing.allocation.disk.watermark.flood_stage=95%] as percentage or bytes"
    )
)]
fn watermarks_must_rise_from_low_to_flood_stage(
    #[case] low: &str,
    #[case] high: &str,
    #[case] flood_stage: &str,
    #[case] refused: Option<&str>,
) {
    assert_eq!(
        Thresholds::check(low, high, flood_stage).err().as_deref(),
        refused
    );
}

fn used(percent: u64) -> DiskUsage {
    DiskUsage {
        total: 1000,
        free: 1000 - percent * 10,
    }
}

#[rstest]
#[case::empty(0, Level::Below)]
#[case::at_the_low_watermark(85, Level::Below)]
#[case::past_low(86, Level::Low)]
#[case::past_high(91, Level::High)]
#[case::past_flood_stage(96, Level::FloodStage)]
fn a_disk_is_above_each_watermark_it_passes(#[case] percent: u64, #[case] level: Level) {
    assert_eq!(Thresholds::default().level(&used(percent)), level);
}

#[test]
fn a_free_bytes_watermark_counts_what_is_free() {
    let thresholds = Thresholds::from_settings(|name| match name {
        super::LOW => Some("300b"),
        super::HIGH => Some("200b"),
        super::FLOOD_STAGE => Some("100b"),
        _ => None,
    });
    assert_eq!(thresholds.level(&used(75)), Level::Low);
    assert_eq!(thresholds.level(&used(85)), Level::High);
    assert_eq!(thresholds.level(&used(95)), Level::FloodStage);
}

#[test]
fn levels_are_off_when_disabled_or_with_one_data_node() {
    let disks = BTreeMap::from([("a".to_owned(), used(99))]);
    assert!(Thresholds::default().levels(&disks, 1).is_empty());
    let off = Thresholds::from_settings(|name| (name == super::ENABLED).then_some("false"));
    assert!(off.levels(&disks, 3).is_empty());
    assert_eq!(Thresholds::default().levels(&disks, 3).len(), 1);
}

fn member(id: &str) -> Member {
    Member {
        id: id.to_owned(),
        name: id.to_owned(),
        roles: vec!["data".to_owned()],
        ..Member::default()
    }
}

/// Nodes `a`, `b` and `c`, with `full` at `percent` used and the others empty, then an index of one shard and
/// `replicas` replicas.
fn cluster(full: &str, percent: u64, replicas: u32) -> ClusterState {
    let mut state = ClusterState::default();
    for (version, id) in (1..).zip(["a", "b", "c"]) {
        state.apply(&Command::Join(member(id)), version);
    }
    let disks =
        ["a", "b", "c"].map(|id| (id.to_owned(), used(if id == full { percent } else { 0 })));
    state.apply(&Command::Disk(BTreeMap::from(disks)), 4);
    let index = IndexShards {
        name: "logs".to_owned(),
        shards: 1,
        replicas,
        delayed_ms: 0,
        ..IndexShards::default()
    };
    state.apply(
        &Command::Metadata(Metadata {
            indices: BTreeMap::from([("u1".to_owned(), index)]),
            ..Metadata::default()
        }),
        5,
    );
    state
}

fn holds(state: &ClusterState, node: &str) -> bool {
    let copies = &state.allocation["u1"][0];
    copies.primary.as_deref() == Some(node) || copies.replicas.iter().any(|id| id == node)
}

#[rstest]
#[case::below_low(80, true)]
#[case::past_low(86, false)]
#[case::past_high(91, false)]
fn a_replica_goes_only_to_a_node_below_the_low_watermark(
    #[case] percent: u64,
    #[case] takes: bool,
) {
    // The primary goes to `a`, which has the lowest id.
    let state = cluster("c", percent, 2);
    assert_eq!(holds(&state, "c"), takes);
    let copies = &state.allocation["u1"][0];
    assert_eq!(copies.replicas.len(), if takes { 2 } else { 1 });
}

#[test]
fn a_new_primary_may_go_past_the_low_watermark_but_not_the_high_one() {
    // `a` has the lowest id, so a new primary goes there when it may.
    assert_eq!(
        cluster("a", 86, 0).allocation["u1"][0].primary.as_deref(),
        Some("a")
    );
    assert_ne!(
        cluster("a", 91, 0).allocation["u1"][0].primary.as_deref(),
        Some("a")
    );
}

#[test]
fn a_replica_waits_for_a_node_whose_disk_frees_up() {
    let mut state = cluster("c", 86, 2);
    assert!(!holds(&state, "c"));
    let disks = ["a", "b", "c"].map(|id| (id.to_owned(), used(10)));
    state.apply(&Command::Disk(BTreeMap::from(disks)), 6);
    assert!(holds(&state, "c"));
}

#[rstest]
#[case::below_low(0, true)]
#[case::past_low(86, false)]
fn a_copy_moves_only_to_a_node_below_the_low_watermark(#[case] percent: u64, #[case] moves: bool) {
    let mut state = ClusterState::default();
    for (version, id) in (1..).zip(["a", "b"]) {
        state.apply(&Command::Join(member(id)), version);
    }
    let index = IndexShards {
        name: "logs".to_owned(),
        shards: 2,
        replicas: 1,
        delayed_ms: 0,
        ..IndexShards::default()
    };
    let metadata = Metadata {
        indices: BTreeMap::from([("u1".to_owned(), index)]),
        ..Metadata::default()
    };
    state.apply(&Command::Metadata(metadata), 3);
    let mut version = 4;
    for shard in 0..2 {
        let copies = state.allocation["u1"][shard as usize].clone();
        for node in copies.replicas {
            let copy = CopyOf {
                uuid: "u1".to_owned(),
                shard,
                node,
                term: copies.term,
            };
            state.apply(&Command::InSync(copy), version);
            version += 1;
        }
    }
    // `a` and `b` hold two copies each; `c` joins with none, two fewer.
    let disks =
        ["a", "b", "c"].map(|id| (id.to_owned(), used(if id == "c" { percent } else { 0 })));
    state.apply(&Command::Disk(BTreeMap::from(disks)), version);
    state.apply(&Command::Join(member("c")), version + 1);
    let moving = state.allocation["u1"]
        .iter()
        .any(|copies| copies.moving.is_some());
    assert_eq!(moving, moves);
}

#[rstest]
#[case::a_share("85%", 1_000, 400, 250)]
#[case::full("85%", 1_000, 100, 0)]
#[case::bytes("300b", 1_000, 400, 100)]
#[case::exactly("400b", 1_000, 400, 0)]
fn a_disk_has_room_below_a_watermark(
    #[case] mark: &str,
    #[case] total: u64,
    #[case] free: u64,
    #[case] room: u64,
) {
    let mark = Watermark::parse(mark).unwrap();
    assert_eq!(mark.room(&DiskUsage { total, free }), room);
}
