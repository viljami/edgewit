use rstest::rstest;

use super::*;

#[test]
fn a_position_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(Position::load(dir.path()).unwrap(), None);
    let position = Position {
        next: Next::After("5".to_owned()),
        last: "5".to_owned(),
        part: Some("shardId-1".to_owned()),
        resumed: 2,
    };
    position.save(dir.path()).unwrap();
    assert_eq!(Position::load(dir.path()).unwrap(), Some(position));
}

#[rstest]
#[case::offset(Next::Offset(3), "3")]
#[case::record(Next::At("4".to_owned()), "4")]
#[case::after_a_record(Next::After("5".to_owned()), "5")]
#[case::oldest(Next::Oldest, "non-existing-sequence-number")]
#[case::time(Next::Since(6), "non-existing-sequence-number")]
fn a_new_reader_shows_where_it_starts(#[case] next: Next, #[case] last: &str) {
    let expected = Position {
        next: next.clone(),
        last: last.to_owned(),
        part: None,
        resumed: 0,
    };
    assert_eq!(Position::before(next), expected);
}

#[test]
fn a_damaged_file_is_no_new_start() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(FILE), "{").unwrap();
    assert!(Position::load(dir.path()).is_err());
}

#[test]
fn a_file_that_cannot_be_read_is_no_new_start() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(FILE)).unwrap();
    assert!(Position::load(dir.path()).is_err());
}

#[test]
fn a_position_says_no_more_than_it_needs_to() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(FILE), r#"{"next":{"offset":3},"last":"3"}"#).unwrap();
    assert_eq!(
        Position::load(dir.path()).unwrap(),
        Some(Position::before(Next::Offset(3)))
    );
}
