use serde_json::json;
use tantivy::{
    collector::Count,
    doc,
    query::TermQuery,
    schema::{STORED, STRING, Schema},
};

use super::*;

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
    };

    store
        .put("1", &doc, &fields::extract(&mappings(), &doc.source))
        .unwrap();
    store.commit(1).unwrap();

    assert_eq!(keyword_hits(&store, "k", "x"), 1);
    assert_eq!(keyword_hits(&store, "k", "y"), 1);
    assert_eq!(keyword_hits(&store, "k", "z"), 0);
}
