use std::collections::BTreeSet;

use edgewit_cluster::{
    ClusterState, Member,
    state::{Copies, search::SearchCopies},
};
use edgewit_core::{catalog::IndexMeta, settings::IndexSettings};
use rstest::rstest;

use super::{Entry, Source, alone, in_cluster, percent, render_entry};
use crate::cluster::recovery::log::PeerRecovery;

const STARTED: u64 = 1_000;

fn member(id: &str) -> Member {
    Member {
        id: id.to_owned(),
        name: format!("node-{id}"),
        transport: format!("10.0.0.{}:9300", id.len()),
        ..Member::default()
    }
}

fn index(created: u64, shards: u32) -> IndexMeta {
    IndexMeta {
        data_stream: None,
        name: "logs".to_owned(),
        uuid: "uuid-logs".to_owned(),
        creation_date: created,
        settings: IndexSettings {
            number_of_shards: shards,
            ..IndexSettings::default()
        },
        mappings: edgewit_core::mapping::Mappings::default(),
        aliases: std::collections::BTreeMap::new(),
        closed: false,
        ingestion_paused: false,
        ingestion_resumed: edgewit_core::ingestion::Resumed::default(),
        shown_fields: None,
        masked_fields: None,
        shown_documents: None,
        scripts: edgewit_core::scripts::Shelf::default(),
    }
}

/// One shard with its primary on `a` and a replica on `b`, in sync when `synced`.
fn cluster(synced: bool) -> ClusterState {
    let mut state = ClusterState::default();
    for id in ["a", "b"] {
        state.members.insert(id.to_owned(), member(id));
    }
    let in_sync = if synced {
        BTreeSet::from(["b".to_owned()])
    } else {
        BTreeSet::new()
    };
    state.allocation.insert(
        "uuid-logs".to_owned(),
        vec![Copies {
            primary: Some("a".to_owned()),
            term: 1,
            replicas: vec!["b".to_owned()],
            in_sync,
            moving: None,
            restored: None,
            search: SearchCopies::default(),
        }],
    );
    state
}

fn peer(catch_up: bool, done: bool) -> PeerRecovery {
    PeerRecovery {
        uuid: "uuid-logs".to_owned(),
        shard: 0,
        source: "a".to_owned(),
        target: "b".to_owned(),
        catch_up,
        start_ms: 5_000,
        stop_ms: 5_250,
        ops: 3,
        bytes: 120,
        done,
    }
}

#[rstest]
#[case::created_since_start(STARTED, Source::EmptyStore)]
#[case::opened_at_start(STARTED - 1, Source::ExistingStore)]
fn a_lone_node_recovers_every_primary_from_a_store(#[case] created: u64, #[case] source: Source) {
    let entries = alone(&index(created, 2), &member("a"), STARTED);
    assert_eq!(entries.len(), 2);
    assert!(
        entries
            .iter()
            .all(|entry| entry.primary && entry.source == source && entry.done())
    );
}

#[rstest]
#[case::whole_copy_running(false, false, "INDEX")]
#[case::catch_up_running(true, false, "TRANSLOG")]
#[case::finished(true, true, "DONE")]
fn a_replica_with_a_record_recovered_from_its_peer(
    #[case] catch_up: bool,
    #[case] done: bool,
    #[case] stage: &str,
) {
    let entries = in_cluster(
        &index(0, 1),
        &cluster(done),
        &[peer(catch_up, done)],
        STARTED,
    );
    let replica = entries
        .iter()
        .find(|entry| !entry.primary)
        .expect("a replica");
    assert_eq!(replica.stage(), stage);
    assert_eq!(
        replica.from.as_ref().map(|from| from.id.as_str()),
        Some("a")
    );
    assert_eq!((replica.start_ms, replica.stop_ms), (5_000, 5_250));
    let primary = entries
        .iter()
        .find(|entry| entry.primary)
        .expect("a primary");
    assert_eq!(primary.source, Source::ExistingStore);
}

#[test]
fn a_replica_without_a_record_recovered_from_its_primary_and_is_done() {
    let entries = in_cluster(&index(0, 1), &cluster(true), &[], STARTED);
    let replica = entries
        .iter()
        .find(|entry| !entry.primary)
        .expect("a replica");
    assert!(matches!(&replica.source, Source::Peer(peer) if peer.source == "a" && peer.done));
}

#[test]
fn an_unallocated_shard_has_no_entry() {
    assert!(in_cluster(&index(0, 1), &ClusterState::default(), &[], STARTED).is_empty());
}

#[rstest]
#[case::nothing(0, 0, "100.0%")]
#[case::a_third(1, 3, "33.3%")]
#[case::all(7, 7, "100.0%")]
fn percentages_have_one_decimal(#[case] part: u64, #[case] total: u64, #[case] text: &str) {
    assert_eq!(percent(part, total), text);
}

#[test]
fn a_catch_up_renders_as_a_peer_recovery_of_translog_operations() {
    let entry = Entry {
        shard: 0,
        primary: false,
        target: member("b"),
        source: Source::Peer(peer(true, false)),
        from: Some(member("a")),
        start_ms: 5_000,
        stop_ms: 5_250,
    };
    insta::assert_json_snapshot!(render_entry(&entry), @r#"
    {
      "id": 0,
      "index": {
        "files": {
          "percent": "0.0%",
          "recovered": 0,
          "reused": 0,
          "total": 0
        },
        "size": {
          "percent": "100.0%",
          "recovered_in_bytes": 0,
          "reused_in_bytes": 0,
          "total_in_bytes": 0
        },
        "source_throttle_time_in_millis": 0,
        "target_throttle_time_in_millis": 0,
        "total_time_in_millis": 250
      },
      "primary": false,
      "source": {
        "host": "10.0.0.1",
        "id": "a",
        "ip": "10.0.0.1",
        "name": "node-a",
        "transport_address": "10.0.0.1:9300"
      },
      "stage": "TRANSLOG",
      "start_time_in_millis": 5000,
      "stop_time_in_millis": 5250,
      "target": {
        "host": "10.0.0.1",
        "id": "b",
        "ip": "10.0.0.1",
        "name": "node-b",
        "transport_address": "10.0.0.1:9300"
      },
      "total_time_in_millis": 250,
      "translog": {
        "percent": "100.0%",
        "recovered": 3,
        "total": 3,
        "total_on_start": 3,
        "total_time_in_millis": 250
      },
      "type": "PEER",
      "verify_index": {
        "check_index_time_in_millis": 0,
        "total_time_in_millis": 0
      }
    }
    "#);
}
