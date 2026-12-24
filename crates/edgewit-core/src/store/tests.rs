use serde_json::json;
use tantivy::{
    collector::Count,
    doc,
    query::TermQuery,
    schema::{IndexRecordOption, STORED, STRING, Schema},
};

use super::*;
use crate::{mapping::Unindexed, search::column::Columns};

const MEMORY: usize = 15 << 20;

fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {"k": {"type": "keyword"}}})).unwrap()
}

/// A tantivy index in `dir` with the schema Edgewit wrote before `_fields`, holding one document.
fn write_old_index(dir: &Path, next_seq_no: u64) {
    fs::create_dir_all(dir).unwrap();
    let mut schema = Schema::builder();
    let id = schema.add_text_field("_id", STRING | STORED);
    let source = schema.add_bytes_field("_source", STORED);
    let version = schema.add_u64_field("_version", STORED);
    let seq_no = schema.add_u64_field("_seq_no", STORED);
    let index = Index::create_in_dir(dir, schema.build()).unwrap();
    let mut writer: IndexWriter = index.writer_with_num_threads(1, MEMORY).unwrap();
    writer
        .add_document(
            doc!(id => "1", source => br#"{"k":"a"}"#.to_vec(), version => 2u64, seq_no => 4u64),
        )
        .unwrap();
    let mut commit = writer.prepare_commit().unwrap();
    commit.set_payload(&serde_json::to_string(&Payload { next_seq_no }).unwrap());
    commit.commit().unwrap();
}

fn keyword_hits(store: &Store, path: &str, text: &str) -> usize {
    let fields = store.schema_fields().fields;
    let mut term = Term::from_field_json_path(fields, path, true);
    term.append_type_and_str(text);
    store
        .searcher()
        .search(&TermQuery::new(term, IndexRecordOption::Basic), &Count)
        .unwrap()
}

#[test]
fn an_index_without_fields_is_rebuilt_from_its_source() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tantivy");
    write_old_index(&path, 5);

    let (store, next_seq_no) = Store::open(&path, MEMORY, &mappings()).unwrap();

    assert_eq!(next_seq_no, 5);
    assert!(!path.with_extension("old").exists());
    let doc = store.lookup("1").unwrap().unwrap();
    assert_eq!(
        (doc.source.as_str(), doc.version, doc.seq_no),
        (r#"{"k":"a"}"#, 2, 4)
    );
    assert_eq!(keyword_hits(&store, "k", "a"), 1);
}

#[test]
fn an_interrupted_rebuild_starts_again_from_the_old_index() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tantivy");
    write_old_index(&path.with_extension("old"), 5);
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("partial"), "half written").unwrap();

    let (store, _) = Store::open(&path, MEMORY, &mappings()).unwrap();

    assert!(!path.join("partial").exists());
    assert_eq!(keyword_hits(&store, "k", "a"), 1);
}

/// An index from M5 to M7 has `_fields` but not `_text` and `_norms`: it is rebuilt, and its text becomes searchable.
#[test]
fn an_index_without_text_is_rebuilt_from_its_source() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tantivy");
    fs::create_dir_all(&path).unwrap();
    let mut schema = Schema::builder();
    let id = schema.add_text_field("_id", STRING | STORED);
    let source = schema.add_bytes_field("_source", STORED);
    let version = schema.add_u64_field("_version", STORED);
    let seq_no = schema.add_u64_field("_seq_no", STORED);
    schema.add_json_field(FIELDS, STRING);
    let index = Index::create_in_dir(&path, schema.build()).unwrap();
    let mut writer: IndexWriter = index.writer_with_num_threads(1, MEMORY).unwrap();
    let text = br#"{"t":"Hello World"}"#.to_vec();
    writer
        .add_document(doc!(id => "1", source => text, version => 1u64, seq_no => 0u64))
        .unwrap();
    let mut commit = writer.prepare_commit().unwrap();
    commit.set_payload(&serde_json::to_string(&Payload { next_seq_no: 1 }).unwrap());
    commit.commit().unwrap();
    let mappings = Mappings::parse(&json!({"properties": {"t": {"type": "text"}}})).unwrap();

    let (store, _) = Store::open(&path, MEMORY, &mappings).unwrap();

    let mut term = Term::from_field_json_path(store.schema_fields().text, "t", true);
    term.append_type_and_str("hello");
    let hits = store
        .searcher()
        .search(&TermQuery::new(term, IndexRecordOption::Basic), &Count)
        .unwrap();
    assert_eq!(hits, 1);
}

#[test]
fn mapped_values_are_indexed_by_path() {
    let dir = tempfile::tempdir().unwrap();
    let (mut store, _) = Store::open(dir.path(), MEMORY, &mappings()).unwrap();
    let doc = StoredDoc {
        source: r#"{"k":["x","y"]}"#.to_owned(),
        version: 1,
        seq_no: 0,
        routing: None,
    };

    store
        .put("1", &doc, &fields::extract(&mappings(), "1", &doc.source))
        .unwrap();
    store.commit(1).unwrap();

    assert_eq!(keyword_hits(&store, "k", "x"), 1);
    assert_eq!(keyword_hits(&store, "k", "y"), 1);
    assert_eq!(keyword_hits(&store, "k", "z"), 0);
}

#[test]
fn a_keyword_without_an_index_is_in_a_column_alone() {
    let dir = tempfile::tempdir().unwrap();
    let mut mappings = Mappings::parse(&json!({"properties": {
        "k": {"type": "keyword"}, "bare": {"type": "keyword", "index": false},
    }}))
    .unwrap();
    mappings.unindexed = Unindexed::Columns;
    let (mut store, _) = Store::open(dir.path(), MEMORY, &mappings).unwrap();
    let doc = StoredDoc {
        source: r#"{"k":"x","bare":["y","x"]}"#.to_owned(),
        version: 1,
        seq_no: 0,
        routing: None,
    };
    let values = fields::indexed(&mappings, "1", &doc.source);
    store.put("1", &doc, &values).unwrap();
    store.commit(1).unwrap();

    assert_eq!(keyword_hits(&store, "k", "x"), 1);
    let searcher = store.searcher();
    let reader = searcher.segment_reader(0);
    for (name, terms) in [(FIELDS, 1), (NORMS, 0)] {
        let field = reader.schema().get_field(name).unwrap();
        let index = reader.inverted_index(field).unwrap();
        assert_eq!(index.terms().num_terms(), terms, "{name}");
    }
    let columns = Columns::open(reader, "bare").unwrap();
    assert_eq!(columns.texts(0), ["y", "x"]);
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
    }
}

/// A `kill -9` between writing a commit's delete files and its `meta.json` leaves those files behind. Replaying the
/// same deletes after the restart writes files of the same names, which tantivy refuses unless the leftovers are
/// collected first.
#[test]
fn files_a_crashed_commit_left_behind_do_not_block_the_replay() {
    let dir = tempfile::tempdir().unwrap();
    let live = dir.path().join("live");
    let crashed = dir.path().join("crashed");
    let (mut store, _) = Store::open(&live, MEMORY, &mappings()).unwrap();
    let doc = StoredDoc {
        source: r#"{"k":"a"}"#.to_owned(),
        version: 1,
        seq_no: 0,
        routing: None,
    };
    store.put("1", &doc, &[]).unwrap();
    store
        .put(
            "2",
            &StoredDoc {
                seq_no: 1,
                ..doc.clone()
            },
            &[],
        )
        .unwrap();
    store.commit(2).unwrap();
    store.remove("1").unwrap();
    // The crash: the next commit wrote its delete files, but not its meta.json.
    let meta = fs::read(live.join("meta.json")).unwrap();
    store.commit(3).unwrap();
    drop(store);
    copy_dir(&live, &crashed);
    fs::write(crashed.join("meta.json"), meta).unwrap();

    let (mut replayed, next_seq_no) = Store::open(&crashed, MEMORY, &mappings()).unwrap();
    replayed.remove("1").unwrap();
    replayed.commit(3).unwrap();

    assert_eq!(next_seq_no, 2);
    assert_eq!(replayed.lookup("1").unwrap(), None);
}

#[test]
fn a_new_index_compresses_its_documents_with_zstd_in_16_kib_blocks() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = Store::open(&dir.path().join("tantivy"), MEMORY, &mappings()).unwrap();

    let settings = store.index.settings();
    assert!(
        matches!(settings.docstore_compression, Compressor::Zstd(_)),
        "{:?}",
        settings.docstore_compression
    );
    assert_eq!(settings.docstore_blocksize, 16_384);
}

#[test]
fn an_index_written_with_lz4_keeps_reading_after_zstd_segments_join_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tantivy");
    let (store, _) = Store::open(&path, MEMORY, &mappings()).unwrap();
    drop(store);
    // An index made before ADR 0082: the same schema, LZ4 settings in its meta.json.
    let meta = path.join("meta.json");
    let text = fs::read_to_string(&meta).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    json["index_settings"]["docstore_compression"] = json!("lz4");
    fs::write(&meta, json.to_string()).unwrap();
    let doc = |source: &str| StoredDoc {
        source: source.to_owned(),
        version: 1,
        seq_no: 0,
        routing: None,
    };

    let (mut store, _) = Store::open(&path, MEMORY, &mappings()).unwrap();
    store.put("old", &doc(r#"{"k":"a"}"#), &[]).unwrap();
    store.commit(1).unwrap();
    assert!(matches!(
        store.index.settings().docstore_compression,
        Compressor::Lz4
    ));

    assert_eq!(store.lookup("old").unwrap().unwrap().source, r#"{"k":"a"}"#);
}

#[test]
fn an_abandoned_store_writes_nothing_more() {
    let dir = tempfile::tempdir().unwrap();
    let (mut store, _) = Store::open(dir.path(), MEMORY, &mappings()).unwrap();
    let put = |store: &mut Store, source: &str| {
        let doc = StoredDoc {
            source: source.to_owned(),
            version: 1,
            seq_no: 0,
            routing: None,
        };
        let values = fields::extract(&mappings(), "1", source);
        store.put("1", &doc, &values).unwrap();
    };
    put(&mut store, r#"{"k":"a"}"#);
    assert!(store.has_writer());

    store.abandon();

    assert!(!store.has_writer());
    store.commit(1).unwrap();
    assert_eq!(keyword_hits(&store, "k", "a"), 0);
    // The lock of its writer is free for the store that takes its place.
    let (mut next, _) = Store::open(dir.path(), MEMORY, &mappings()).unwrap();
    put(&mut next, r#"{"k":"b"}"#);
    next.commit(1).unwrap();
    assert_eq!(keyword_hits(&next, "k", "b"), 1);
}
