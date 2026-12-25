use std::path::Path;

use rstest::rstest;

use super::{below, lines};

/// A name counts from the folder, and cannot lead out of it.
#[rstest]
#[case::plain("a.txt", Some("/files/a.txt"))]
#[case::folder("a/b.txt", Some("/files/a/b.txt"))]
#[case::dots("./a//../b/./c.txt", Some("/files/b/c.txt"))]
#[case::back_again("../files/a.txt", Some("/files/a.txt"))]
#[case::whole("/files/a.txt", Some("/files/a.txt"))]
#[case::empty("", Some("/files"))]
#[case::up("../a.txt", None)]
#[case::up_later("a/../../b.txt", None)]
#[case::far_up("../../../../files2/a.txt", None)]
#[case::beside("../files2/a.txt", None)]
#[case::elsewhere("/etc/passwd", None)]
#[case::a_name_that_no_file_has("a\0b", None)]
fn paths(#[case] name: &str, #[case] expected: Option<&str>) {
    let found = below(Path::new("/files"), name);
    assert_eq!(found.as_deref(), expected.map(Path::new));
}

#[rstest]
#[case::none("", &[])]
#[case::unix("a\nb\n", &["a", "b"])]
#[case::windows("a\r\nb", &["a", "b"])]
#[case::old_macs("a\rb\r", &["a", "b"])]
#[case::empty_ones("\n\r\n\r\ra\n\nb", &["", "", "", "", "a", "", "b"])]
fn lines_as_in_java(#[case] text: &str, #[case] expected: &[&str]) {
    assert_eq!(lines(text).collect::<Vec<_>>(), expected);
}
