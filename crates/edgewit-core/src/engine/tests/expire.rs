//! `data.retention`: documents past their age go (ADR 0012).

use super::*;

const DAY: i64 = 86_400_000;
const NOW: i64 = 1_800_000_000_000;

/// An index whose documents expire after one day, by `@timestamp`.
fn timed(engine: &Engine, name: &str) -> IndexMeta {
    let mut meta = IndexMeta::new(name).unwrap();
    meta.settings.retention_days = Some(1);
    meta.mappings = crate::mapping::Mappings::parse(
        &serde_json::json!({"properties": {"@timestamp": {"type": "date"}}}),
    )
    .unwrap();
    engine.catalog().create(meta.clone()).unwrap();
    meta
}

fn at(millis: i64) -> String {
    format!(r#"{{"@timestamp":{millis}}}"#)
}

fn segments(engine: &Engine, index: &str) -> usize {
    let (_, shard) = engine.index_for(index, "0").unwrap();
    shard.searcher().segment_readers().len()
}

fn opstamp(dir: &Path, meta: &IndexMeta) -> u64 {
    let tantivy = dir.join("indices").join(&meta.uuid).join("tantivy");
    tantivy::Index::open_in_dir(tantivy)
        .unwrap()
        .load_metas()
        .unwrap()
        .opstamp
}

#[test]
fn expire_drops_whole_old_segments_and_keeps_recent_and_untimed_documents() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    engine.recover().unwrap();
    let meta = timed(&engine, "logs");
    put(&engine, "logs", "old1", &at(NOW - 10 * DAY));
    put(&engine, "logs", "old2", &at(NOW - 9 * DAY));
    engine.refresh("logs").unwrap();
    put(&engine, "logs", "old3", &at(NOW - 2 * DAY));
    put(&engine, "logs", "new", &at(NOW - DAY / 2));
    put(&engine, "logs", "untimed", "{}");
    engine.refresh("logs").unwrap();
    assert_eq!(segments(&engine, "logs"), 2);

    assert_eq!(engine.expire(NOW), vec![("logs".to_owned(), 3)]);

    for id in ["old1", "old2", "old3"] {
        assert_eq!(source(&engine, "logs", id), None, "{id}");
    }
    assert_eq!(source(&engine, "logs", "new"), Some(at(NOW - DAY / 2)));
    assert_eq!(source(&engine, "logs", "untimed"), Some("{}".to_owned()));
    assert_eq!(segments(&engine, "logs"), 1, "the all-old segment is gone");

    let before = opstamp(dir.path(), &meta);
    assert_eq!(engine.expire(NOW), Vec::new());
    assert_eq!(
        opstamp(dir.path(), &meta),
        before,
        "nothing expired, nothing committed"
    );
}

/// The flood stage block lets retention free the disk; a block on deletes stops it.
#[rstest::rstest]
#[case::flood_stage("read_only_allow_delete", 1)]
#[case::read_only("read_only", 0)]
#[case::write("write", 0)]
fn expire_waits_for_a_block_on_deletes(#[case] block: &str, #[case] expired: usize) {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    engine.recover().unwrap();
    timed(&engine, "logs");
    put(&engine, "logs", "old", &at(NOW - 2 * DAY));
    let body = format!(r#"{{"index.blocks.{block}":true}}"#);
    let update = crate::settings::Update::from_body(body.as_bytes()).unwrap();
    let set = |meta: &mut IndexMeta| meta.update_settings(&update);
    engine.catalog().update_resolved("logs", None, set).unwrap();
    assert_eq!(engine.expire(NOW).len(), expired);
}

#[test]
fn an_immutable_index_loses_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    engine.recover().unwrap();
    engine.catalog().keep_unchanged(|name| name == "ledger");
    for name in ["ledger", "logs"] {
        timed(&engine, name);
        put(&engine, name, "old", &at(NOW - 2 * DAY));
    }

    assert_eq!(engine.expire(NOW), [("logs".to_owned(), 1)]);
}

#[test]
fn expire_keeps_a_document_with_any_recent_timestamp() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    engine.recover().unwrap();
    timed(&engine, "logs");
    let both = format!(r#"{{"@timestamp":[{},{}]}}"#, NOW - 10 * DAY, NOW);
    put(&engine, "logs", "both", &both);
    engine.refresh("logs").unwrap();

    assert_eq!(engine.expire(NOW), Vec::new());
    assert_eq!(source(&engine, "logs", "both"), Some(both));
}

#[test]
fn expire_sees_writes_not_yet_refreshed() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    engine.recover().unwrap();
    timed(&engine, "logs");
    put(&engine, "logs", "old", &at(NOW - 10 * DAY));

    assert_eq!(engine.expire(NOW), vec![("logs".to_owned(), 1)]);
    assert_eq!(source(&engine, "logs", "old"), None);
}

#[test]
fn expire_leaves_indices_without_retention_alone() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("keep").unwrap();
    meta.mappings = crate::mapping::Mappings::parse(
        &serde_json::json!({"properties": {"@timestamp": {"type": "date"}}}),
    )
    .unwrap();
    engine.catalog().create(meta).unwrap();
    put(&engine, "keep", "old", &at(NOW - 10 * DAY));
    engine.refresh("keep").unwrap();

    assert_eq!(engine.expire(NOW), Vec::new());
    assert_eq!(source(&engine, "keep", "old"), Some(at(NOW - 10 * DAY)));
}
