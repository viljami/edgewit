use rstest::rstest;

use super::{Cursor, unsupported};

fn cursor(left: Option<u64>) -> Cursor {
    Cursor {
        scroll: "edgewit-scroll:7".to_owned(),
        query: "SELECT k FROM a".to_owned(),
        fetch: 2,
        left,
    }
}

#[test]
fn a_cursor_reads_back_as_written() {
    let written = cursor(Some(5)).encode();

    assert!(written.starts_with("n:"), "{written}");
    assert_eq!(Cursor::decode(&written), Ok(cursor(Some(5))));
}

#[rstest]
#[case::no_prefix("abc")]
#[case::odd("n:abc")]
#[case::not_hex("n:zz")]
#[case::not_a_cursor("n:7b7d")]
fn other_text_is_an_unsupported_cursor(#[case] text: &str) {
    assert_eq!(Cursor::decode(text), Err(unsupported()));
}

#[rstest]
#[case::full_page(None, 2, Some(cursor(None)))]
#[case::short_page(None, 1, None)]
#[case::limit_left(Some(5), 2, Some(cursor(Some(3))))]
#[case::limit_reached(Some(2), 2, None)]
fn only_a_full_page_within_the_limit_has_a_next(
    #[case] left: Option<u64>,
    #[case] rows: u64,
    #[case] next: Option<Cursor>,
) {
    assert_eq!(cursor(left).after(rows), next);
}
