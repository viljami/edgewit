use tantivy::{
    Index, IndexWriter, TantivyDocument,
    schema::{JsonObjectOptions, Schema},
};

use super::*;
use crate::{search::column::Num, store::FIELDS};

/// A segment of `docs` documents where document `d` has `n: d % 10`, and every seventh has no `n`.
fn scan(docs: u32, test: Test) -> ColumnScan {
    let mut schema = Schema::builder();
    let field = schema.add_json_field(FIELDS, JsonObjectOptions::default().set_fast("raw"));
    let index = Index::create_in_ram(schema.build());
    let mut writer: IndexWriter = index.writer_with_num_threads(1, 15_000_000).unwrap();
    for d in 0..docs {
        let mut doc = TantivyDocument::new();
        let value = if d % 7 == 0 {
            serde_json::json!({})
        } else {
            serde_json::json!({"n": d % 10})
        };
        doc.add_object(field, serde_json::from_value(value).unwrap());
        writer.add_document(doc).unwrap();
    }
    writer.commit().unwrap();
    let reader = index.reader().unwrap().searcher();
    let segment = reader.segment_reader(0);
    let columns = Columns::open(segment, "n").unwrap();
    ColumnScan::new(columns, test, segment.max_doc(), 1.0)
}

fn expected(docs: u32) -> Vec<DocId> {
    (0..docs).filter(|d| d % 7 != 0 && d % 10 == 3).collect()
}

fn three() -> Test {
    Test::AnyOf(vec![Num::Int(3)])
}

#[test]
fn advancing_finds_every_match_across_blocks() {
    let docs = 3 * BLOCK + 17;
    let mut scan = scan(docs, three());
    let mut found = Vec::new();
    while scan.doc() != TERMINATED {
        found.push(scan.doc());
        scan.advance();
    }
    assert_eq!(found, expected(docs));
}

#[test]
fn seeking_lands_on_the_first_match_at_or_after_the_target() {
    let docs = 3 * BLOCK + 17;
    let all = expected(docs);
    let mut scan = scan(docs, three());
    for target in [
        0,
        5,
        13,
        14,
        BLOCK - 1,
        BLOCK + 3,
        2 * BLOCK + 500,
        2 * BLOCK + 503,
    ] {
        let want = all
            .iter()
            .copied()
            .find(|&d| d >= target)
            .unwrap_or(TERMINATED);
        assert_eq!(scan.seek(target), want, "seek {target}");
        assert_eq!(scan.doc(), want);
    }
    assert_eq!(scan.seek(docs + 5), TERMINATED);
    assert_eq!(scan.advance(), TERMINATED);
}

#[test]
fn a_seek_on_a_match_past_the_block_then_advances_in_order() {
    let docs = 2 * BLOCK;
    let all = expected(docs);
    let mut scan = scan(docs, three());
    let target = all.iter().copied().find(|&d| d > BLOCK + 100).unwrap();
    assert_eq!(scan.seek(target), target);
    let next = all.iter().copied().find(|&d| d > target).unwrap();
    assert_eq!(scan.advance(), next);
}

#[test]
fn tests_without_value_lookups_scan_document_by_document() {
    let docs = BLOCK + 10;
    let mut scan = scan(docs, Test::Exists);
    let mut found = Vec::new();
    while scan.doc() != TERMINATED {
        found.push(scan.doc());
        scan.advance();
    }
    assert_eq!(found, (0..docs).filter(|d| d % 7 != 0).collect::<Vec<_>>());
}

#[test]
fn galloping_counts_the_documents_before_the_target() {
    let docs: Vec<DocId> = (0..100).map(|d| d * 3).collect();
    for target in [0, 1, 3, 4, 50, 297, 298, 1000] {
        assert_eq!(
            gallop(&docs, target),
            docs.partition_point(|&d| d < target),
            "{target}"
        );
    }
    assert_eq!(gallop(&[], 5), 0);
}
