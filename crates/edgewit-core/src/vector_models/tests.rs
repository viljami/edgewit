use super::{Models, Trained};
use crate::vector::{DataType, Space};

#[test]
fn they_are_kept_in_their_file() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(Models::load(dir.path()).unwrap(), Models::default());

    let trained = Trained {
        dimension: 4,
        data_type: DataType::Byte,
        space: Space::InnerProduct,
        sketched: false,
    };
    let mut models = Models::default();
    models.put("a", trained);
    models.put("b", trained);
    models.remove("b");
    models.save(dir.path()).unwrap();

    let read = Models::load(dir.path()).unwrap();
    assert_eq!(read, models);
    assert_eq!(read.get("a"), Some(trained));
    assert_eq!(read.get("b"), None);

    std::fs::write(dir.path().join(super::FILE), "nothing").unwrap();
    assert!(Models::load(dir.path()).is_err());
}

#[test]
fn a_file_that_cannot_be_read_is_not_taken_for_none() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(super::FILE)).unwrap();
    assert!(Models::load(dir.path()).is_err());
}
