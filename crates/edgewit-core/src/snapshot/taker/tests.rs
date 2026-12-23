use std::sync::Arc;

use rstest::rstest;
use serde_json::json;
use tempfile::TempDir;

use super::{Taker, Takers};
use crate::snapshot::{
    Repositories,
    layout::{self, Index, Info},
    store::FsStore,
};

/// A node `n1` in its second run, in a cluster whose node `n2` has left.
#[derive(Debug)]
struct Second;

fn taker(cluster: &str, node: &str, started: u64) -> Taker {
    Taker {
        cluster_uuid: cluster.to_owned(),
        node: node.to_owned(),
        started,
    }
}

impl Takers for Second {
    fn this(&self) -> Taker {
        taker("ours", "n1", 2)
    }

    fn is_gone(&self, other: &Taker) -> bool {
        other.cluster_uuid == "ours" && (other.node == "n2" || *other == taker("ours", "n1", 1))
    }
}

fn running(taker: Option<Taker>) -> Info {
    let index = Index {
        body: json!({}),
        shards: 2,
        data_stream: None,
    };
    Info {
        snapshot: "nightly".to_owned(),
        uuid: "test-uuid".to_owned(),
        indices: [("logs".to_owned(), index)].into(),
        include_global_state: false,
        metadata: None,
        start_time_in_millis: 5,
        end_time_in_millis: 5,
        shards_total: 2,
        shards_failed: 0,
        in_progress: true,
        taker,
    }
}

/// The repository `backups`, whose snapshot `nightly` is `taker`'s and has the first `shards` of its two shards.
fn repository(taker: Option<Taker>, shards: u32) -> (Repositories, FsStore, TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let repositories = Repositories::new(dir.path());
    repositories.allow(vec![dir.path().to_owned()]);
    let body = json!({"type": "fs", "settings": {"location": "b"}});
    repositories.put("backups", &body).unwrap();
    let store = FsStore::new(&dir.path().join("b"));
    layout::write_info(&store, &running(taker)).unwrap();
    for number in 0..shards {
        layout::write_shard(&store, "nightly", "logs", number, &[]).unwrap();
    }
    (repositories, store, dir)
}

#[rstest]
#[case::an_earlier_run(Some(taker("ours", "n1", 1)), 1, "PARTIAL", 1)]
#[case::an_earlier_run_that_wrote_all(Some(taker("ours", "n1", 1)), 2, "SUCCESS", 0)]
#[case::a_node_that_left(Some(taker("ours", "n2", 7)), 0, "PARTIAL", 2)]
#[case::this_run(Some(taker("ours", "n1", 2)), 1, "IN_PROGRESS", 0)]
#[case::another_cluster(Some(taker("theirs", "n1", 1)), 1, "IN_PROGRESS", 0)]
#[case::an_older_release(None, 1, "IN_PROGRESS", 0)]
fn a_snapshot_ends_with_its_taker(
    #[case] taker: Option<Taker>,
    #[case] written: u32,
    #[case] state: &str,
    #[case] failed: u64,
) {
    let (repositories, store, _dir) = repository(taker, written);
    repositories.set_takers(Arc::new(Second));

    let one = repositories.snapshot(&store, "backups", "nightly").unwrap();
    let all = repositories.snapshots(&store, "backups").unwrap();

    assert_eq!((one.state(), one.shards_failed), (state, failed));
    assert_eq!(all, [one]);
}

#[rstest]
#[case::its_own(taker("ours", "n1", 1), "PARTIAL")]
#[case::of_a_node_that_left(taker("ours", "n2", 7), "IN_PROGRESS")]
#[case::still_running(taker("ours", "n1", 2), "IN_PROGRESS")]
fn a_node_writes_down_the_end_of_its_own_snapshots(#[case] taker: Taker, #[case] state: &str) {
    let (repositories, store, _dir) = repository(Some(taker), 1);
    repositories.set_takers(Arc::new(Second));

    repositories.end_own("backups").unwrap();

    let stored = layout::read_info(&store, "backups", "nightly").unwrap();
    assert_eq!(stored.state(), state);
}

#[test]
fn a_new_snapshot_names_this_run() {
    let (repositories, _store, _dir) = repository(None, 0);
    assert_eq!(repositories.taker(), None);
    repositories.set_takers(Arc::new(Second));
    assert_eq!(repositories.taker(), Some(taker("ours", "n1", 2)));
}
