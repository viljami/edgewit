use rstest::rstest;

use super::*;

fn params(pairs: &[(&str, &str)]) -> Params {
    let pairs = pairs.iter();
    pairs
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

#[rstest]
#[case::the_first(&[("notes", "a")], "Wrote to scratchpad: a", r#"["a"]"#)]
#[case::one_more(&[("notes", "b"), (NOTES, r#"["a"]"#)], "Wrote to scratchpad: b", r#"["a","b"]"#)]
#[case::with_all(&[("notes", "b"), (NOTES, r#"["a"]"#), ("return_history", "true")], "Scratchpad updated. Full content:\n- a\n- b", r#"["a","b"]"#)]
fn a_note_is_kept(#[case] given: &[(&str, &str)], #[case] said: &str, #[case] notes: &str) {
    let mut given = params(given);
    assert_eq!(write(&mut given).unwrap(), said);
    assert_eq!(given[NOTES], notes);
}

#[rstest]
#[case::missing(&[])]
#[case::empty(&[("notes", "")])]
fn no_note_is_refused(#[case] given: &[(&str, &str)]) {
    let refusal = write(&mut params(given)).unwrap_err();
    assert_eq!(
        refusal.reason,
        "Parameter 'notes' is required for WriteToScratchPadTool."
    );
}

#[rstest]
#[case::none(&[], "Scratchpad is empty.")]
#[case::some(&[(NOTES, r#"["a","b"]"#)], "Notes from scratchpad:\n- a\n- b")]
#[case::with_what_is_always_there(&[(NOTES, r#"["a"]"#), ("persistent_notes", "p")], "Notes from scratchpad:\n- a\n- p")]
#[case::which_is_there_once(&[(NOTES, r#"["p"]"#), ("persistent_notes", "p")], "Notes from scratchpad:\n- p")]
#[case::and_can_be_empty(&[("persistent_notes", "")], "Scratchpad is empty.")]
fn notes_are_read(#[case] given: &[(&str, &str)], #[case] said: &str) {
    assert_eq!(read(&mut params(given)), said);
}
