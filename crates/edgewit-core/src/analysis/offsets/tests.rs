//! Offsets through one and through several rounds of edits.

use rstest::rstest;

use super::{Edit, Filtered};

fn edit(start: usize, end: usize, with: &str) -> Edit {
    Edit {
        start,
        end,
        with: with.to_owned(),
    }
}

#[rstest]
#[case::nothing_changed("abc", &[], "abc", &[0, 1, 2, 3])]
#[case::shorter("a--b", &[edit(1, 3, "")], "ab", &[0, 3, 4])]
#[case::longer("a:b", &[edit(1, 2, "xyz")], "axyzb", &[0, 1, 1, 1, 2, 3])]
#[case::wide_characters("😀-é", &[edit(4, 5, "")], "😀é", &[0, 0, 0, 0, 5, 5, 7])]
fn offsets_of_the_text_that_was_given(
    #[case] text: &str,
    #[case] edits: &[Edit],
    #[case] left: &str,
    #[case] expected: &[usize],
) {
    let mut filtered = Filtered::new(text);
    filtered.edit(edits);
    let offset = filtered.offsets();

    let offsets: Vec<usize> = (0..=left.len()).map(offset).collect();

    assert_eq!(filtered.text, left);
    assert_eq!(offsets, expected);
}

#[test]
fn the_second_filter_corrects_what_the_first_left() {
    let mut filtered = Filtered::new("<b>a-b</b>");
    filtered.edit(&[edit(0, 3, ""), edit(6, 10, "")]);
    filtered.edit(&[edit(1, 2, "")]);
    let offset = filtered.offsets();

    assert_eq!(filtered.text, "ab");
    assert_eq!([offset(0), offset(1)], [3, 5]);
}
