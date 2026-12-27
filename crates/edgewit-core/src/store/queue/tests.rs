//! Which documents wait for the writer.

use std::{
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

use rstest::rstest;
use tantivy::{
    TantivyDocument,
    schema::{Field, document::Document},
};

use super::{Queue, Queued, size};
use crate::{
    fields::Indexed,
    geo::shape::{Geometry, Place, pieces::Indexable},
    semver::Version,
    vector::DataType,
};

const SOON: Duration = Duration::from_millis(100);
const LATE: Duration = Duration::from_secs(20);

/// Puts a document of `size` bytes in a `queue` of 10 from another thread, and says when it is in.
fn enter(queue: &Arc<Queue>, size: usize) -> mpsc::Receiver<Queued> {
    let (sender, receiver) = mpsc::channel();
    let queue = Arc::clone(queue);
    thread::spawn(move || sender.send(queue.enter(TantivyDocument::new(), size, 10)));
    receiver
}

#[rstest]
#[case::nothing_before(&[], 10, true)]
#[case::a_large_one_alone(&[], 11, true)]
#[case::just_enough_room(&[3, 3], 4, true)]
#[case::not_enough_room(&[3, 3], 5, false)]
#[case::behind_a_large_one(&[11], 1, false)]
fn a_document_waits_for_room(#[case] before: &[usize], #[case] size: usize, #[case] fits: bool) {
    let queue = Arc::new(Queue::default());
    let before: Vec<Queued> = before
        .iter()
        .map(|&size| queue.enter(TantivyDocument::new(), size, 100))
        .collect();
    let entered = enter(&queue, size);
    let at_once = entered.recv_timeout(if fits { LATE } else { SOON });
    assert_eq!(at_once.is_ok(), fits);
    drop(before);
    assert!(
        fits || entered.recv_timeout(LATE).is_ok(),
        "it never came in"
    );
}

#[test]
fn the_writer_makes_room_when_it_takes_a_document() {
    let queue = Arc::new(Queue::default());
    let mut document = TantivyDocument::new();
    document.add_u64(Field::from_field_id(0), 7);
    let first = queue.enter(document.clone(), 10, 10);
    let entered = enter(&queue, 1);
    assert_eq!(first.into_tantivy_document(), document);
    assert!(entered.recv_timeout(LATE).is_ok());
}

#[test]
fn a_document_does_not_wait_forever() {
    let queue = Arc::new(Queue::default());
    let _first = queue.enter(TantivyDocument::new(), 10, 10);
    let _second = queue.enter_within(SOON, TantivyDocument::new(), 10, 10);
}

#[test]
fn a_value_counts_with_its_path() {
    let shape = Geometry::Point(Place {
        x: 1.0,
        y: 2.0,
        z: None,
    });
    let shape = Indexable::of(&shape, true).unwrap();
    let length = shape.code.len();
    assert!(length > 0);
    let vector = Indexed::Vector {
        data_type: DataType::Float,
        vector: vec![0.5; 100],
        is_sketched: false,
    };
    let version = Version::parse("1.2.3").unwrap();
    let values = [
        ("shape".to_owned(), Indexed::Shape(Box::new(shape))),
        ("path".to_owned(), Indexed::Keyword("value".to_owned())),
        ("n".to_owned(), Indexed::Long(1)),
        ("r".to_owned(), Indexed::Range("0".repeat(32))),
        ("v".to_owned(), vector),
        ("b".to_owned(), Indexed::Version(Box::new(version))),
    ];
    assert_eq!(size(&values), 5 + length + 9 + 9 + 33 + 401 + 1 + 5 + 63);
}
