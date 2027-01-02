use std::collections::BTreeMap;

use edgewit_cluster::{
    Command, Metadata,
    state::{
        IndexShards,
        disk::{DiskUsage, Thresholds, Watermark},
        search::Wanted,
    },
};
use edgewit_core::settings::remote_store::RemoteStore;
use rstest::rstest;
use tempfile::TempDir;

use super::*;
use crate::error::OpenSearchError;

/// A remote-backed index of two shards.
fn index(name: &str) -> IndexMeta {
    let mut meta = IndexMeta::new(name).unwrap();
    meta.uuid = format!("{name}-id");
    meta.settings.number_of_shards = 2;
    meta.settings.remote_store = Some(RemoteStore {
        segments: "s".to_owned(),
        translog: "t".to_owned(),
    });
    meta
}

/// A node `d` with the `data` role and, unless it `is_hot`, `w` with `warm`, that hold `indices`. Each disk has 1000
/// bytes, of which `free` are.
fn cluster(indices: &[IndexMeta], is_hot: bool, free: u64) -> ClusterState {
    let mut state = ClusterState::default();
    let member = |id: &str, role: &str| Member {
        id: id.to_owned(),
        roles: vec![role.to_owned()],
        version: env!("CARGO_PKG_VERSION").to_owned(),
        ..Member::default()
    };
    state.apply(&Command::Join(member("d", "data")), 1);
    if !is_hot {
        state.apply(&Command::Join(member("w", "warm")), 2);
    }
    let shards = indices.iter().map(|meta| {
        let shards = IndexShards {
            shards: meta.settings.number_of_shards,
            search: Wanted {
                copies: 0,
                only: meta.settings.blocks.is_search_only(),
            },
            ..IndexShards::default()
        };
        (meta.uuid.clone(), shards)
    });
    let metadata = Metadata {
        indices: shards.collect(),
        disk: Thresholds {
            low: Watermark::FreeBytes(100),
            ..Thresholds::default()
        },
        ..Metadata::default()
    };
    state.apply(&Command::Metadata(metadata), 3);
    let disk = DiskUsage { total: 1000, free };
    let disks = ["d", "w"].map(|id| (id.to_owned(), disk));
    state.apply(&Command::Disk(BTreeMap::from(disks)), 4);
    state
}

/// The settings that let `most` indices move each way.
fn settings(most: &str) -> (TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::load(dir.path()).unwrap();
    let limits = [TO_WARM, TO_HOT].map(|name| (name.to_owned(), most.into()));
    store.set_transient(&limits.into_iter().collect());
    (dir, store)
}

fn reason(refused: &OpenSearchError) -> String {
    refused.reason().to_owned()
}

/// What is wrong with moving `meta`, beside `others`.
fn refusal(
    meta: &IndexMeta,
    others: &[IndexMeta],
    to: Tier,
    state: &ClusterState,
) -> Option<(u16, String)> {
    let wanted = Move {
        meta,
        to,
        state,
        indices: others,
    };
    let refused = wanted.check(&settings("1").1).err()?;
    Some((refused.status().as_u16(), reason(&refused)))
}

fn moving(name: &str, to_warm: bool) -> IndexMeta {
    let mut meta = index(name);
    meta.settings.start_moving(to_warm, 7);
    meta
}

fn warm(name: &str) -> IndexMeta {
    let mut meta = moving(name, true);
    meta.settings.arrive();
    meta
}

#[test]
fn an_index_that_is_not_remote_backed_stays() {
    let mut meta = index("logs");
    meta.settings.remote_store = None;
    let state = cluster(std::slice::from_ref(&meta), false, 500);
    let why = "Rejecting tiering request because index [logs] does not have remote store enabled";
    assert_eq!(
        refusal(&meta, &[], Tier::Warm, &state),
        Some((400, why.to_owned()))
    );
    assert_eq!(
        refusal(&meta, &[], Tier::Hot, &state),
        Some((400, why.to_owned()))
    );
}

#[test]
fn a_cluster_without_a_warm_node_has_no_warm_tier() {
    let meta = index("logs");
    let state = cluster(std::slice::from_ref(&meta), true, 500);
    let why = "Rejecting tiering request for index [logs] because there are no nodes found with the warm role";
    assert_eq!(
        refusal(&meta, &[], Tier::Warm, &state),
        Some((400, why.to_owned()))
    );
    // To come back it needs none.
    assert_eq!(refusal(&warm("logs"), &[], Tier::Hot, &state), None);
}

#[rstest]
#[case::hot(index("logs"), Tier::Hot, "HOT", "HOT", "WARM")]
#[case::warm(warm("logs"), Tier::Warm, "WARM", "WARM", "HOT")]
#[case::on_its_way_to_warm(moving("logs", true), Tier::Hot, "HOT", "HOT_TO_WARM", "WARM")]
#[case::on_its_way_to_hot(moving("logs", false), Tier::Warm, "WARM", "WARM_TO_HOT", "HOT")]
fn an_index_leaves_the_tier_it_is_on(
    #[case] meta: IndexMeta,
    #[case] to: Tier,
    #[case] target: &str,
    #[case] is: &str,
    #[case] needed: &str,
) {
    let state = cluster(std::slice::from_ref(&meta), false, 500);
    let why = format!(
        "Cannot migrate index [logs] to {target} tier: index is currently in [{is}] tier. Index must be in {needed} tier \
         to perform this migration."
    );
    assert_eq!(refusal(&meta, &[], to, &state), Some((400, why)));
}

#[test]
fn a_red_index_stays() {
    let meta = index("logs");
    let mut state = cluster(std::slice::from_ref(&meta), false, 500);
    let live = ["w".to_owned()].into();
    state.apply(&Command::LiveAt { live, at: 1 }, 9);
    let why = "Rejecting tiering request because index [logs] is in RED status and cannot be migrated to [WARM]";
    assert_eq!(
        refusal(&meta, &[], Tier::Warm, &state),
        Some((400, why.to_owned()))
    );
}

#[test]
fn an_index_without_primaries_of_its_own_is_not_red() {
    let mut meta = index("logs");
    meta.settings.blocks.search_only(true);
    let state = cluster(std::slice::from_ref(&meta), false, 500);
    assert_eq!(refusal(&meta, &[], Tier::Warm, &state), None);
}

#[rstest]
#[case::to_warm(index("logs"), Tier::Warm, true, "HOT_TO_WARM")]
#[case::to_hot(warm("logs"), Tier::Hot, false, "WARM_TO_HOT")]
fn no_more_indices_move_at_once_than_the_setting_says(
    #[case] meta: IndexMeta,
    #[case] to: Tier,
    #[case] to_warm: bool,
    #[case] kind: &str,
) {
    let state = cluster(std::slice::from_ref(&meta), false, 500);
    let why = format!(
        "Rejecting tiering request for index [logs] because there are too many in-flight tiering requests of type \
         [{kind}]"
    );
    let same_way = [moving("a", to_warm), warm("b")];
    assert_eq!(refusal(&meta, &same_way, to, &state), Some((429, why)));
    let other_way = [moving("a", !to_warm), warm("b"), index("c")];
    assert_eq!(refusal(&meta, &other_way, to, &state), None);
}

/// Every shard has 100 bytes, so that an index has 200.
#[rstest]
#[case::to_warm(index("logs"), Tier::Warm, 301, 300, "enough space on all warm nodes")]
#[case::to_hot_with_a_replica(
    warm("logs"),
    Tier::Hot,
    501,
    500,
    "enough [HOT] capacity. Please add more HOT nodes"
)]
fn the_nodes_need_room_below_the_low_watermark(
    #[case] meta: IndexMeta,
    #[case] to: Tier,
    #[case] enough: u64,
    #[case] too_little: u64,
    #[case] lacks: &str,
) {
    let check = |free, others: &[IndexMeta]| {
        let held = [std::slice::from_ref(&meta), others].concat();
        let mut state = cluster(&held, false, free);
        // The disks of the other tier are full, which does not matter.
        let other = if to == Tier::Warm { "d" } else { "w" };
        state.disk.get_mut(other).unwrap().free = 0;
        let wanted = Move {
            meta: &meta,
            to,
            state: &state,
            indices: others,
        };
        assert!(wanted.may_lack_room());
        let size =
            |uuid: &str, _, node: &str| u64::from(node == "d" && uuid.ends_with("-id")) * 100;
        wanted.check_room(size).map_err(|refused| reason(&refused))
    };
    assert_eq!(check(enough, &[]), Ok(()));
    let why = format!(
        "Rejecting migration request for index [[logs/logs-id]] since we don't have {lacks}"
    );
    assert_eq!(check(too_little, &[]), Err(why.clone()));
    // Another index on the same way takes its part.
    let other = moving("other", to == Tier::Warm);
    assert_eq!(check(enough, std::slice::from_ref(&other)), Err(why));
    let other = moving("other", to != Tier::Warm);
    assert_eq!(check(enough, std::slice::from_ref(&other)), Ok(()));
}

#[test]
fn room_counts_only_where_the_disks_are_known_and_watched() {
    let meta = index("logs");
    let may_lack_room = |state: &ClusterState| {
        let wanted = Move {
            meta: &meta,
            to: Tier::Warm,
            state,
            indices: &[],
        };
        wanted.may_lack_room()
    };
    let mut state = cluster(std::slice::from_ref(&meta), false, 500);
    assert!(may_lack_room(&state));
    state.metadata.disk.enabled = false;
    assert!(!may_lack_room(&state));
    state.metadata.disk.enabled = true;
    state.disk.remove("w");
    assert!(!may_lack_room(&state));
}

#[test]
fn an_older_node_would_not_move_it() {
    let meta = index("logs");
    let mut state = cluster(std::slice::from_ref(&meta), false, 500);
    let node = state.members.get_mut("d").unwrap();
    node.version = "38.0.0".to_owned();
    let (status, why) = refusal(&meta, &[], Tier::Warm, &state).unwrap();
    assert_eq!(status, 400);
    assert!(why.contains("until every node"), "{why}");
}
