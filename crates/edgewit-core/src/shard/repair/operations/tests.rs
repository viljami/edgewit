use super::super::super::{Change, Shard};
use crate::wal::{Op, Record};

const MEMORY: usize = 15 << 20;

fn write(shard: &Shard, id: &str, source: Option<&str>) {
    let change = source.map_or(Change::Delete, |source| Change::Index(source.to_owned()));
    shard.write(id, |_| Ok(change)).unwrap();
}

fn read(shard: &super::Operations) -> Vec<(u64, String, Option<String>)> {
    shard
        .iter()
        .map(Result::unwrap)
        .map(|record| (record.seq_no, record.id, record.source))
        .collect()
}

fn shard() -> (Shard, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let shard = Shard::open(dir.path(), MEMORY, &crate::mapping::Mappings::default()).unwrap();
    (shard, dir)
}

/// Writes go on while a copy is sent: it stays what the shard held when it was listed, though its segments are gone.
#[test]
fn later_writes_and_merges_change_nothing_that_was_listed() {
    let (shard, _dir) = shard();
    for id in ["a", "b", "c"] {
        write(&shard, id, Some(r#"{"v":1}"#));
        shard.snapshot().unwrap();
    }
    write(&shard, "a", Some(r#"{"v":2}"#));
    let (listed, next) = shard.snapshot().unwrap();

    write(&shard, "b", Some(r#"{"v":2}"#));
    write(&shard, "c", None);
    write(&shard, "d", Some(r#"{"v":1}"#));
    shard.force_merge(1).unwrap();

    let held = |seq_no, id: &str, source: &str| (seq_no, id.to_owned(), Some(source.to_owned()));
    assert_eq!(
        read(&listed),
        [
            held(1, "b", r#"{"v":1}"#),
            held(2, "c", r#"{"v":1}"#),
            held(3, "a", r#"{"v":2}"#),
        ]
    );
    assert_eq!((listed.len(), listed.is_empty(), next), (3, false, 4));
    let (now, next) = shard.snapshot().unwrap();
    assert_eq!((now.len(), next), (3, 7));
}

#[test]
fn records_held_here_come_at_their_place() {
    let (shard, _dir) = shard();
    for id in ["a", "b"] {
        write(&shard, id, Some("{}"));
    }
    let (mut listed, _) = shard.snapshot().unwrap();
    let delete = |seq_no, id: &str| Record {
        seq_no,
        op: Op::Delete,
        id: id.to_owned(),
        version: 2,
        source: None,
        routing: None,
    };
    listed.add(vec![delete(7, "z"), delete(0, "y")]);
    let ids: Vec<String> = read(&listed).into_iter().map(|(_, id, _)| id).collect();
    assert_eq!(ids, ["a", "y", "b", "z"]);
}

#[test]
fn an_empty_shard_has_none() {
    let (shard, _dir) = shard();
    let (listed, next) = shard.snapshot().unwrap();
    assert_eq!((listed.len(), listed.is_empty(), next), (0, true, 0));
    assert_eq!(format!("{listed:?}"), "Operations { len: 0, .. }");
}
