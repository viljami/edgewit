use serde_json::{Value, json};
use tantivy::{SegmentReader, directory::RamDirectory};

use super::*;
use crate::{
    fields::indexed,
    mapping::Mappings,
    store::{Store, memory::Memory},
};

fn segment(documents: &[Value]) -> SegmentReader {
    let place = json!({"properties": {"g": {"type": "geo_point"}}});
    let mappings = Mappings::parse(&place).unwrap();
    let (store, _) = Store::over(Box::new(RamDirectory::create()), 15_000_000).unwrap();
    let mut memory = Memory::new(store.searcher().schema(), store.schema_fields()).unwrap();
    for document in documents {
        let values = indexed(&mappings, "1", &document.to_string());
        memory.add((None, None), &values).unwrap();
    }
    memory.searcher().unwrap().segment_reader(0).clone()
}

fn lats(points: &mut Points, columns: &Columns, doc: DocId) -> Vec<f64> {
    let mut lats: Vec<f64> = points
        .of(columns, doc)
        .iter()
        .map(|at| at.lat.round())
        .collect();
    lats.sort_by(f64::total_cmp);
    lats
}

/// Each place read alone is what it is once all are read.
#[test]
fn a_document_has_its_places_however_they_are_read() {
    let documents: Vec<Value> = (0..200)
        .map(|n| match n % 4 {
            0 => json!({}),
            1 => json!({"g": [[1, n % 80], [2, -(n % 80)]]}),
            _ => json!({"g": {"lat": n % 80, "lon": n}}),
        })
        .collect();
    let columns = Columns::open(&segment(&documents), "g").unwrap();
    let mut points = Points::default();
    let first: Vec<_> = (0..200)
        .map(|doc| lats(&mut points, &columns, doc))
        .collect();
    assert!(matches!(points, Points::All(_)), "{points:?}");
    let second: Vec<_> = (0..200)
        .map(|doc| lats(&mut points, &columns, doc))
        .collect();

    assert_eq!(first, second);
    assert_eq!(first[0], [0.0; 0]);
    assert_eq!(first[5], [-5.0, 5.0]);
    assert_eq!(first[42], [42.0]);
}

/// The first few documents don't make it read every place.
#[test]
fn few_documents_read_their_own_places() {
    let documents: Vec<Value> = (0..200).map(|n| json!({"g": [n % 170, n % 80]})).collect();
    let columns = Columns::open(&segment(&documents), "g").unwrap();
    let mut points = Points::default();
    for doc in 0..3 {
        assert_eq!(points.of(&columns, doc).len(), 1);
    }
    assert!(matches!(points, Points::Counted(3)), "{points:?}");
    points.of(&columns, 3);
    assert!(matches!(points, Points::All(_)), "{points:?}");
}
