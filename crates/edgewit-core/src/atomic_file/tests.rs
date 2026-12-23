use super::*;

#[test]
fn a_file_is_read_as_the_text_that_was_written() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "a.json", b"{}").unwrap();
    write(dir.path(), "b", b"\xff").unwrap();
    assert_eq!(read_to_string(&dir.path().join("a.json")).unwrap(), "{}");
    let err = read_to_string(&dir.path().join("b")).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
}

#[test]
fn a_directory_that_exists_is_made_and_a_file_in_its_place_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    for _ in 0..2 {
        create_dir_all(&dir.path().join("a/b")).unwrap();
    }
    assert!(dir.path().join("a/b").is_dir());
    fs::write(dir.path().join("file"), "").unwrap();
    create_dir_all(&dir.path().join("file")).unwrap_err();
}
