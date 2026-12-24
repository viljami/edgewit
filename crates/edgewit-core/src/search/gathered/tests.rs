//! What a list of documents with their scores is to the queries around it.

use tantivy::{
    DocAddress, Index, IndexWriter, TERMINATED, TantivyDocument,
    query::{EnableScoring, Query},
    schema::Schema,
};

use super::{Gathered, Gathering};

/// The second and the fourth of four documents, with the scores 3 and 5.
fn gathered() -> (Index, Gathered) {
    let index = Index::create_in_ram(Schema::builder().build());
    let mut writer: IndexWriter = index.writer_with_num_threads(1, 15_000_000).unwrap();
    for _ in 0..4 {
        writer.add_document(TantivyDocument::default()).unwrap();
    }
    writer.commit().unwrap();
    let mut gathered = Gathering::new(&index.reader().unwrap().searcher(), "a list");
    gathered.add(DocAddress::new(0, 1), 3.0);
    gathered.add(DocAddress::new(0, 3), 5.0);
    (index, gathered.finish().unwrap())
}

#[test]
fn a_boost_multiplies_each_score() {
    let (index, gathered) = gathered();
    let searcher = index.reader().unwrap().searcher();
    let weight = gathered.weight(EnableScoring::disabled_from_searcher(&searcher));
    let mut docs = weight
        .unwrap()
        .scorer(searcher.segment_reader(0), 2.0)
        .unwrap();

    let mut found = Vec::new();
    while docs.doc() != TERMINATED {
        found.push((docs.doc(), docs.score()));
        docs.advance();
    }

    assert_eq!(found, [(1, 6.0), (3, 10.0)]);
}

#[test]
fn a_score_is_explained_for_a_document_that_is_there() {
    let (index, gathered) = gathered();
    let searcher = index.reader().unwrap().searcher();

    let explained = gathered.explain(&searcher, DocAddress::new(0, 3)).unwrap();
    assert_eq!(explained.value().to_string(), "5");
    assert!(gathered.explain(&searcher, DocAddress::new(0, 2)).is_err());
}
