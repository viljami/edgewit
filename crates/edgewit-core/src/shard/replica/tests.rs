use std::path::Path;

use super::super::{Change, Shard};
use crate::wal::{Op, Record};

const MEMORY: usize = 15 << 20;

fn open(dir: &Path) -> Shard {
    Shard::open(dir, MEMORY, &crate::mapping::Mappings::default()).unwrap()
}

#[test]
fn replicated_records_that_leave_a_gap_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let replica = open(dir.path());
    let at = |seq_no: u64| Record {
        seq_no,
        op: Op::Index,
        id: format!("d{seq_no}"),
        version: 1,
        source: Some("{}".to_owned()),
        routing: None,
    };
    assert_eq!(replica.apply_replicated(&[at(0), at(1)], 1).unwrap(), 2);
    let refused = replica.apply_replicated(&[at(3)], 1).unwrap_err();
    assert_eq!(refused.to_string(), "missed operations 2 to 2");
    assert_eq!(replica.checkpoint().next_seq_no, 2);
    assert_eq!(replica.apply_replicated(&[at(1), at(2)], 1).unwrap(), 3);
}

/// The primary of an older release that comes back as a replica does not say which term it wrote in.
#[test]
fn a_copy_with_documents_of_no_known_term_takes_no_writes() {
    let dir = tempfile::tempdir().unwrap();
    let returned = open(dir.path());
    returned
        .write("lost", |_| Ok(Change::Index("{}".to_owned())))
        .unwrap();
    let next = Record {
        seq_no: 1,
        op: Op::Index,
        id: "new".to_owned(),
        version: 1,
        source: Some("{}".to_owned()),
        routing: None,
    };

    let refused = returned.apply_replicated(&[next], 2).unwrap_err();
    assert_eq!(
        refused.to_string(),
        "this copy holds the documents of primary term 0, not 2: it must be recovered first"
    );
    assert_eq!(returned.checkpoint().term, 0);
}
