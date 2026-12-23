use rstest::rstest;
use tantivy_fst::Automaton;

use super::{super::Fuzzy, Near};

/// How many letters the prefix has in common with the shortest start of `words` near it.
#[rstest]
#[case::itself("nobel", "nobel", Some(4))]
#[case::a_letter_less("nobel", "nobl", Some(3))]
#[case::another_letter("nibel", "nobel", Some(1))]
#[case::a_letter_more("nbel", "nobel", Some(1))]
#[case::two_swapped("nboel", "nobel", Some(1))]
#[case::another_first_letter("mobel", "nobel", None)]
#[case::two_edits("nibal", "nobel", None)]
#[case::the_words_end("nobel", "nob", None)]
#[case::too_short_for_edits("no", "nu", None)]
#[case::short_and_the_same("no", "nobel", Some(2))]
fn letters_in_common(#[case] prefix: &str, #[case] words: &str, #[case] same: Option<usize>) {
    let near = Near::new(&[prefix.to_owned()], false, &Fuzzy::default());

    assert_eq!(near.same(words), same);
}

#[rstest]
#[case::of_two_bytes(false, "n\u{e9}bo", None)]
#[case::of_one_character(true, "n\u{e9}bo", Some(1))]
#[case::of_three_bytes(true, "n\u{20ac}bo", Some(1))]
#[case::of_four_bytes(true, "n\u{1d4b3}bo", Some(1))]
fn an_edit(#[case] unicode_aware: bool, #[case] words: &str, #[case] same: Option<usize>) {
    let fuzzy = Fuzzy {
        unicode_aware,
        ..Fuzzy::default()
    };

    assert_eq!(
        Near::new(&["nobo".to_owned()], false, &fuzzy).same(words),
        same
    );
}

#[test]
fn the_nearest_prefix_counts() {
    let near = Near::new(
        &["abcde".to_owned(), "abxyz".to_owned()],
        false,
        &Fuzzy::default(),
    );

    assert_eq!(near.same("abxyz"), Some(4));
    assert_eq!(near.same("abcde"), Some(4));
    assert_eq!(near.same("abppp"), None);
}

/// Behind a context an edit may be of the separator before the words.
#[rstest]
#[case::without(false, None)]
#[case::with(true, Some(0))]
fn a_separator_before_the_words(#[case] separated: bool, #[case] same: Option<usize>) {
    let fuzzy = Fuzzy {
        prefix_length: 0,
        ..Fuzzy::default()
    };
    let near = Near::new(&["b\u{1f}pri".to_owned()], separated, &fuzzy);

    assert_eq!(near.same("prize"), same);
}

/// The dictionary skips what cannot match, and tests nothing after a start that is near.
#[test]
fn terms_under_a_name() {
    let near = Near::new(&["nobel".to_owned()], false, &Fuzzy::default());
    let under = near.under(b"s/");
    let read = |term: &str| {
        let mut place = under.start();
        for byte in term.bytes() {
            place = under.accept(&place, byte);
        }
        (
            under.is_match(&place),
            under.can_match(&place),
            under.will_always_match(&place),
        )
    };

    assert_eq!(read("s"), (false, true, false));
    assert_eq!(read("s/no"), (false, true, false));
    assert_eq!(read("s/nobe"), (true, true, true));
    assert_eq!(read("s/nobe\0zzz"), (true, true, true));
    assert_eq!(read("s/nob\0"), (false, false, false));
    assert_eq!(read("s/x"), (false, false, false));
    assert_eq!(read("t"), (false, false, false));
}
