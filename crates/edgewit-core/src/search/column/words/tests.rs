use std::time::Duration;

use serde_json::{Value, json};
use tantivy::directory::RamDirectory;

use super::*;
use crate::{
    fields::indexed,
    mapping::Mappings,
    stop::within,
    store::{Store, memory::Memory},
};

/// A segment of `documents`, whose fields `f` and `fo` are `text`.
fn segment(documents: &[Value]) -> SegmentReader {
    let text = json!({"type": "text"});
    let mappings = Mappings::parse(&json!({"properties": {"f": text, "fo": text}})).unwrap();
    let (store, _) = Store::over(Box::new(RamDirectory::create()), 15_000_000).unwrap();
    let searcher = store.searcher();
    let mut memory = Memory::new(searcher.schema(), store.schema_fields()).unwrap();
    for document in documents {
        let values = indexed(&mappings, "1", &document.to_string());
        memory.add((None, None), &values).unwrap();
    }
    memory.searcher().unwrap().segment_reader(0).clone()
}

/// The words of each of the first `documents` documents, as the column has them.
fn words(column: &StrColumn, documents: DocId) -> Vec<Vec<String>> {
    let of = |doc| {
        let ords = column.term_ords(doc);
        let word = |ord| {
            let mut word = String::new();
            assert!(column.ord_to_str(ord, &mut word).unwrap());
            word
        };
        ords.map(word).collect()
    };
    (0..documents).map(of).collect()
}

#[test]
fn a_document_has_each_of_its_words_once_in_order() {
    let segment = segment(&[
        json!({"f": "the quick the fox", "fo": "other"}),
        json!({"fo": "words"}),
        json!({"f": ["b 2", "a b"]}),
    ]);
    let column = column(&segment, "f").unwrap().unwrap();
    assert_eq!(
        words(&column, 3),
        [vec!["fox", "quick", "the"], vec![], vec!["2", "a", "b"]]
    );
}

#[test]
fn a_segment_without_words_has_no_column() {
    let segment = segment(&[json!({"fo": "a"}), json!({"f": "..."})]);
    assert!(column(&segment, "f").unwrap().is_none());
    assert!(column(&segment, "none").unwrap().is_none());
}

/// What a search that ran out of time left out is there for the next one.
#[test]
fn a_part_is_not_kept() {
    let many: Vec<String> = (0..3000).map(|n| format!("w{n:04}")).collect();
    let segment = segment(&[json!({"f": many.join(" ")})]);
    let count = |column: StrColumn| column.term_ords(0).count();

    let (part, late) = within(Some(Duration::ZERO), || column(&segment, "f").unwrap());
    assert!(late);
    assert!(part.is_none_or(|part| count(part) < 3000));
    assert_eq!(count(column(&segment, "f").unwrap().unwrap()), 3000);
}

/// The columns that are kept stay under the limit together.
#[test]
fn kept_columns_have_a_limit() {
    let segment = segment(&[json!({"f": "a b"})]);
    let column = column(&segment, "f").unwrap().unwrap();
    let mut cache = Cache::default();
    let mut kept = |path: &str, bytes| {
        cache.keep(
            (segment.segment_id(), path.to_owned()),
            column.clone(),
            bytes,
            10,
        );
        let paths: Vec<&str> = cache
            .columns
            .keys()
            .map(|(_, path)| path.as_str())
            .collect();
        (paths.concat(), cache.bytes)
    };
    assert_eq!(kept("a", 4), ("a".to_owned(), 4));
    assert_eq!(kept("a", 4), ("a".to_owned(), 4));
    assert_eq!(kept("b", 6), ("ab".to_owned(), 10));
    assert_eq!(kept("c", 11), ("ab".to_owned(), 10));
    assert_eq!(kept("d", 1), ("d".to_owned(), 1));
    assert_eq!(kept("e", 10), ("e".to_owned(), 10));
}
