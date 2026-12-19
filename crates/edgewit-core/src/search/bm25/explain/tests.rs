use rstest::rstest;
use tantivy::{
    Term,
    schema::{Schema, TEXT},
};

use super::word;

#[rstest]
#[case::plain("t", "quick")]
#[case::nested("o.x", "fox")]
#[case::empty("t", "")]
fn word_reads_a_text_term(#[case] path: &str, #[case] text: &str) {
    let mut schema = Schema::builder();
    let field = schema.add_json_field("_text", TEXT);
    let mut term = Term::from_field_json_path(field, path, true);
    term.append_type_and_str(text);

    assert_eq!(word(&term), text);
}
