//! Sets of characters.

use rstest::rstest;

use super::*;

#[rstest]
#[case::ascii('$', true)]
#[case::spanish('¿', true)]
#[case::ideographic('。', true)]
#[case::letter('a', false)]
#[case::currency('€', false)]
fn punctuation_cuts_words(#[case] char: char, #[case] is_mark: bool) {
    assert_eq!(is_punctuation(char), is_mark);
}

#[test]
fn a_set_has_the_ends_of_its_ranges_and_nothing_beside_them() {
    let set = Set::new("[b-dx]");
    let has: String = ('\0'..='z').filter(|char| set.has(*char)).collect();
    assert_eq!(has, "bcdx");
    assert!(!Set::new("two parts").has('t'));
}

#[test]
fn accents_and_marks_differ_in_those_that_take_room() {
    assert!(ACCENTS.has('\u{301}') && MARKS.has('\u{301}'));
    assert!(!ACCENTS.has('\u{93f}') && MARKS.has('\u{93f}'));
}

#[test]
fn what_no_language_uses_yet_is_no_control_character() {
    assert!(
        ['\0', '\u{200b}', '\u{e000}']
            .iter()
            .all(|char| CONTROL.has(*char))
    );
    assert!(!CONTROL.has('\u{378}'));
}

#[test]
fn ideographs_are_words_and_other_east_asian_letters_are_not() {
    assert!(
        [
            '一',
            '龥',
            '㐀',
            '\u{20000}',
            '\u{2a700}',
            '\u{2b740}',
            '\u{2b920}',
            '豈',
            '\u{2f800}'
        ]
        .iter()
        .all(|char| is_ideograph(*char))
    );
    assert!(
        !['の', 'カ', '한', 'a']
            .iter()
            .any(|char| is_ideograph(*char))
    );
}
