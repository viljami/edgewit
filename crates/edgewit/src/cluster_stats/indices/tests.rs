use edgewit_cluster::Member;
use serde_json::json;

use super::{Copy, Placed, Reports, Wanted, section};
use crate::cluster::{report::Report, shards::Figures};

/// A copy of shard 0 of the index `uuid` on `node`, holding `docs` documents of 10 bytes in one segment.
fn copy(uuid: &str, node: &str, primary: bool, docs: u64) -> (Placed, (String, Copy)) {
    let placed = Placed {
        uuid: uuid.to_owned(),
        shard: 0,
        node: node.to_owned(),
        primary,
        started: true,
    };
    let figures = Figures {
        docs,
        deleted: 1,
        bytes: docs * 10,
    };
    let held = Copy {
        uuid: uuid.to_owned(),
        shard: 0,
        figures,
        segments: 1,
    };
    (placed, (node.to_owned(), held))
}

#[test]
fn copies_are_counted_by_index_and_documents_in_primaries_alone() {
    let (placed, held): (Vec<_>, Vec<_>) = [
        copy("a", "n1", true, 5),
        copy("a", "n2", false, 5),
        copy("b", "n1", true, 2),
    ]
    .into_iter()
    .unzip();
    let reports: Reports = ["n1", "n2"]
        .map(|node| {
            let copies = held.iter().filter(|(at, _)| at == node);
            let member = Member {
                id: node.to_owned(),
                ..Member::default()
            };
            let report = Report {
                copies: copies.map(|(_, copy)| copy.clone()).collect(),
                ..Report::default()
            };
            (member, Some(report))
        })
        .into();
    let wanted = Wanted::parse("/p", Some("indices"), Some("shards,docs,store,segments")).unwrap();

    let stats = section(&placed, &reports, &[], &wanted);

    assert_eq!(
        stats,
        json!({
            "count": 2,
            "shards": {
                "total": 3,
                "primaries": 2,
                "replication": 0.5,
                "index": {
                    "shards": {"min": 1, "max": 2, "avg": 1.5},
                    "primaries": {"min": 1, "max": 1, "avg": 1.0},
                    "replication": {"min": 0.0, "max": 1.0, "avg": 0.5},
                },
            },
            "docs": {"count": 7, "deleted": 2},
            "store": {"size_in_bytes": 120, "reserved_in_bytes": 0},
            "segments": {"count": 3},
        })
    );
}

#[test]
fn no_shards_are_an_empty_object() {
    let wanted = Wanted::parse("/p", Some("indices"), Some("shards")).unwrap();

    let stats = section(&[], &Vec::new(), &[], &wanted);

    assert_eq!(stats, json!({"count": 0, "shards": {}}));
}
