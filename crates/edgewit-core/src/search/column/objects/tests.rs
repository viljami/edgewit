//! Where objects are among their documents.

use super::Objects;

#[test]
fn objects_and_documents_lead_to_each_other() {
    let objects = Objects {
        starts: vec![0, 2, 2, 5, 6],
    };
    assert_eq!(objects.count(), 6);
    let inside: Vec<_> = (0..4).map(|doc| objects.inside(doc)).collect();
    assert_eq!(inside, [0..2, 2..2, 2..5, 5..6]);
    assert_eq!(objects.around(&[]), Vec::<u32>::new());
    assert_eq!(objects.around(&[0, 1, 2, 4, 5]), [0, 2, 3]);
    assert_eq!(objects.around(&[1]), [0]);
    assert_eq!(objects.around(&[3, 4]), [2]);
    assert_eq!(objects.around(&[2, 5]), [2, 3]);
}
