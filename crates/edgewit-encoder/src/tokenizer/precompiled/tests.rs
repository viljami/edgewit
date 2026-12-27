//! The table of characters. `tests/files/tokenizers.json` has whole ones, which `SentencePiece` made.

use rstest::rstest;

use super::*;

/// A table that knows only `a`, which becomes `text`: the root points to the unit of `a`, which has a leaf.
fn table(text: &str) -> Precompiled {
    let mut units = vec![0; 256];
    // The root's next units start at 1.
    units[0] = 1 << 10;
    // The unit of `a`: its label, that a leaf follows, and that it is at this place with 2.
    let at = 1 ^ usize::from(b'a');
    units[at] = u32::from(b'a') | 1 << 8 | 2 << 10;
    units[at ^ 2] = 1 << 31 | 2;
    Precompiled {
        units,
        texts: format!("x\0{text}\0y\0"),
    }
}

#[rstest]
#[case::known("a", "[A]")]
#[case::among_others("bab", "b[A]b")]
#[case::beginning_only("a\u{301}", "[A]")]
#[case::together_and_long("a\u{301}\u{301}\u{301}", "[A]\u{301}\u{301}\u{301}")]
#[case::together_and_just_too_long("a\u{20d0}\u{301}", "[A]\u{20d0}\u{301}")]
#[case::unknown("京 b\0", "京 b\0")]
fn known_characters_are_written_anew(#[case] text: &str, #[case] expected: &str) {
    assert_eq!(table("[A]").normalize(text), expected);
}

#[test]
fn a_character_may_become_nothing() {
    assert_eq!(table("").normalize("bab"), "bb");
}

#[test]
fn a_table_that_points_outside_of_itself_knows_nothing() {
    let mut damaged = table("[A]");
    damaged.units.truncate(50);
    assert_eq!(damaged.normalize("a"), "a");
    damaged.units.clear();
    assert_eq!(damaged.normalize("a"), "a");
}

#[test]
fn large_steps_are_written_in_fewer_bits() {
    assert_eq!(offset(3 << 10), 3);
    assert_eq!(offset(3 << 10 | 1 << 9), 3 << 8);
}

#[rstest]
#[case::no_base64("%", false)]
#[case::too_short("AAA=", false)]
#[case::shorter_than_its_size("BAAAAA==", false)]
#[case::no_text("AAAAAP8=", false)]
#[case::empty("AAAAAA==", true)]
fn a_damaged_table_is_nothing(#[case] charsmap: &str, #[case] is_read: bool) {
    assert_eq!(Precompiled::read(charsmap).is_some(), is_read);
}
