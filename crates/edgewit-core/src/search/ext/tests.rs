//! What a search may say to plugins.

use rstest::rstest;

use crate::{
    error::{ErrorKind, IndexError},
    json_tree,
    search::request::search,
};

/// Whether `body` can be read as that of a search.
fn read(body: &str) -> Result<(), IndexError> {
    let body = json_tree::parse(body).unwrap();
    search(Some(&body), None, None).map(|_| ())
}

#[rstest]
#[case::nothing(r#"{"ext": {}}"#)]
#[case::rerank(r#"{"ext": {"rerank": {"query_context": {"query_text": "q"}}}}"#)]
#[case::a_question(r#"{"ext": {"generative_qa_parameters": {"llm_question": "q"}}}"#)]
fn a_part_that_a_processor_reads_is_fine(#[case] body: &str) {
    assert_eq!(read(body), Ok(()));
}

#[rstest]
#[case::another_plugin(
    r#"{"ext": {"rerank": {}, "zork": {}}}"#,
    ErrorKind::NamedObjectNotFoundException,
    "[1:32] unknown field [zork]"
)]
#[case::no_map(
    r#"{"ext": 5}"#,
    ErrorKind::ParsingException,
    "Unknown key for a VALUE_NUMBER in [ext]."
)]
#[case::a_question_that_asks_nothing(
    r#"{"ext": {"generative_qa_parameters": {}}}"#,
    ErrorKind::IllegalArgumentException,
    "At least one of llm_question or llm_messages must be provided."
)]
fn another_part_is_refused(#[case] body: &str, #[case] kind: ErrorKind, #[case] reason: &str) {
    let refused = read(body).unwrap_err();
    assert_eq!((refused.kind, refused.reason.as_str()), (kind, reason));
}
