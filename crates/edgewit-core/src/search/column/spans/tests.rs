use tantivy::{
    Index, IndexWriter, TantivyDocument,
    schema::{FAST, Schema},
};

use super::*;

/// One segment of a fast `i64` field: document `d` holds `values(d)`.
fn column(docs: u32, values: impl Fn(u32) -> Vec<i64>) -> (Column<i64>, DocId) {
    let mut schema = Schema::builder();
    let field = schema.add_i64_field("n", FAST);
    let index = Index::create_in_ram(schema.build());
    let mut writer: IndexWriter = index.writer_with_num_threads(1, 15_000_000).unwrap();
    for d in 0..docs {
        let mut doc = TantivyDocument::new();
        for value in values(d) {
            doc.add_i64(field, value);
        }
        writer.add_document(doc).unwrap();
    }
    writer.commit().unwrap();
    let searcher = index.reader().unwrap().searcher();
    let reader = searcher.segment_reader(0);
    (reader.fast_fields().i64("n").unwrap(), reader.max_doc())
}

#[test]
fn full_columns_give_each_block_its_lowest_and_highest_value() {
    let (column, max_doc) = column(2500, |d| vec![i64::from(d % 1500) - 7]);
    assert_eq!(
        measure(&column, max_doc),
        vec![
            Span {
                values: Some((-7, 1016)),
                missing: false
            },
            Span {
                values: Some((-7, 1492)),
                missing: false
            },
            Span {
                values: Some((541, 992)),
                missing: false
            },
        ]
    );
}

#[test]
fn sparse_and_multivalued_columns_cover_every_value_and_the_missing() {
    let (column, max_doc) = column(2100, |d| match d {
        5 => vec![-40, 90],
        1500..2048 => vec![],
        _ if d < 1024 => vec![3],
        _ if d < 1500 => vec![4],
        _ => vec![],
    });
    assert_eq!(
        measure(&column, max_doc),
        vec![
            Span {
                values: Some((-40, 90)),
                missing: false
            },
            Span {
                values: Some((4, 4)),
                missing: true
            },
            Span {
                values: None,
                missing: true
            },
        ]
    );
}
