//! A commit that fails, as on a full disk, loses no acknowledged write, however many refreshes follow it.

use std::{fs, path::Path};

use rstest::rstest;

use crate::{
    mapping::Mappings,
    shard::{Change, Shard},
};

const MEMORY: usize = 15 << 20;

fn open(dir: &Path) -> Shard {
    Shard::open(dir, MEMORY, &Mappings::default()).unwrap()
}

fn index(shard: &Shard, id: &str, source: &str) {
    let source = source.to_owned();
    shard.write(id, |_| Ok(Change::Index(source))).unwrap();
}

/// Refreshes `shard` while its index's directory is away, so the commit cannot write a file.
fn failed_refresh(shard: &Shard, dir: &Path) {
    let (index, away) = (dir.join("tantivy"), dir.join("away"));
    fs::rename(&index, &away).unwrap();
    shard.refresh().unwrap_err();
    fs::rename(&away, &index).unwrap();
}

fn held(shard: &Shard) -> Vec<(String, String)> {
    let mut held: Vec<_> = ["a", "b", "c", "d"]
        .into_iter()
        .filter_map(|id| Some((id.to_owned(), shard.get(id).unwrap()?.source)))
        .collect();
    held.sort();
    held
}

fn docs<const N: usize>(docs: [(&str, &str); N]) -> Vec<(String, String)> {
    docs.map(|(id, source)| (id.to_owned(), source.to_owned()))
        .into()
}

#[rstest]
#[case::once(1)]
#[case::again(3)]
fn a_refresh_after_a_failed_one_holds_every_write(#[case] failures: usize) {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    index(&shard, "a", r#"{"v":1}"#);
    index(&shard, "b", r#"{"v":1}"#);
    index(&shard, "c", r#"{"v":1}"#);
    shard.refresh().unwrap();
    index(&shard, "a", r#"{"v":2}"#);
    shard.write("b", |_| Ok(Change::Delete)).unwrap();
    let kept = docs([("a", r#"{"v":2}"#), ("c", r#"{"v":1}"#)]);

    for _ in 0..failures {
        failed_refresh(&shard, dir.path());
        assert_eq!(held(&shard), kept);
    }
    shard.refresh().unwrap();

    assert_eq!(held(&shard), kept);
    assert_eq!(shard.searcher().num_docs(), 2);
    drop(shard);
    assert_eq!(held(&open(dir.path())), kept);
}

#[test]
fn writes_after_a_failed_refresh_do_not_push_out_the_ones_before() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    index(&shard, "a", r#"{"v":1}"#);
    index(&shard, "b", r#"{"v":1}"#);
    failed_refresh(&shard, dir.path());
    index(&shard, "b", r#"{"v":2}"#);
    index(&shard, "d", r#"{"v":1}"#);

    shard.refresh().unwrap();

    let kept = docs([
        ("a", r#"{"v":1}"#),
        ("b", r#"{"v":2}"#),
        ("d", r#"{"v":1}"#),
    ]);
    assert_eq!(held(&shard), kept);
    assert_eq!(shard.searcher().num_docs(), 3);
    drop(shard);
    assert_eq!(held(&open(dir.path())), kept);
}
