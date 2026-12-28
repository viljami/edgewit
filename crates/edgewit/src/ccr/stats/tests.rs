use std::collections::BTreeMap;

use serde_json::json;

use super::{Follow, Lead, Stats, follower_stats, leader_stats, merge};
use crate::ccr::settings::Own;
use crate::ccr::store::{Follower, Followers, Status};

fn follower(status: Status, cursor: Option<&str>, leader_visible: u64) -> Follower {
    Follower {
        leader_alias: "edge-1".to_owned(),
        leader_index: "logs".to_owned(),
        status,
        reason: "User initiated".to_owned(),
        cursor: cursor.map(str::to_owned),
        leader_visible,
        user: None,
        generation: 1,
        settings: Own::new(),
    }
}

#[test]
fn follower_stats_count_the_states_and_sum_the_syncing_indices() {
    let followers: Followers = [
        ("a".to_owned(), follower(Status::Syncing, Some("5,6"), 11)),
        ("b".to_owned(), follower(Status::Bootstrapping, None, 0)),
        ("c".to_owned(), follower(Status::Paused, Some("3"), 3)),
    ]
    .into();
    let stats = Stats::default();
    stats.follow("a", |of| {
        of.read = 11;
        of.written = 10;
        of.failed_reads = 1;
        of.write_millis = 7;
    });
    let body = follower_stats(&followers, &stats.followers(), |_| 2);
    assert_eq!(
        body,
        json!({
            "num_syncing_indices": 1, "num_bootstrapping_indices": 1, "num_paused_indices": 1,
            "num_failed_indices": 0, "num_shard_tasks": 2, "num_index_tasks": 2,
            "operations_written": 10, "operations_read": 11, "failed_read_requests": 1,
            "throttled_read_requests": 0, "failed_write_requests": 0, "throttled_write_requests": 0,
            "follower_checkpoint": 9, "leader_checkpoint": 9, "total_write_time_millis": 7,
            "index_stats": {"a": {
                "operations_written": 10, "operations_read": 11, "failed_read_requests": 1,
                "throttled_read_requests": 0, "failed_write_requests": 0, "throttled_write_requests": 0,
                "follower_checkpoint": 9, "leader_checkpoint": 9, "total_write_time_millis": 7,
            }},
        })
    );
}

#[test]
fn leader_stats_sum_every_nodes_counts() {
    let here = Stats::default();
    here.lead(
        "logs",
        Lead {
            read: 3,
            bytes: 30,
            millis: 2,
        },
    );
    let mut all = here.leaders();
    merge(
        &mut all,
        BTreeMap::from([(
            "logs".to_owned(),
            Lead {
                read: 1,
                bytes: 10,
                millis: 1,
            },
        )]),
    );
    let body = leader_stats(&all);
    assert_eq!(body["num_replicated_indices"], 1);
    assert_eq!(
        body["index_stats"]["logs"],
        json!({
            "operations_read": 4, "translog_size_bytes": 0, "operations_read_lucene": 4,
            "operations_read_translog": 0, "total_read_time_lucene_millis": 3,
            "total_read_time_translog_millis": 0, "bytes_read": 40,
        })
    );
    assert_eq!(body["operations_read"], 4);
}

#[test]
fn a_new_manager_forgets_the_follower_counts() {
    let stats = Stats::default();
    stats.follow("a", |of| of.read = 1);
    stats.forget_followers();
    assert_eq!(stats.followers(), BTreeMap::<String, Follow>::new());
}
