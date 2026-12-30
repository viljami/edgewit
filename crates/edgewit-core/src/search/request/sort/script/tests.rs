use rstest::rstest;

use super::*;
use crate::json_tree::parse as tree;

fn read(entry: &str) -> Result<SortSpec, IndexError> {
    let node = tree(&format!(r#"{{"_script":{entry}}}"#)).unwrap();
    parse(&node.fields().unwrap()[0])
}

/// The reasons of `error` from the outside in.
fn reasons(error: IndexError) -> Vec<String> {
    let of = |error: &IndexError| error.detail.as_ref()?.caused_by.clone();
    let errors = std::iter::successors(Some(error), of);
    errors.map(|error| error.reason).collect()
}

/// The parameters come in any order.
#[rstest]
#[case::mode_first(r#"{"mode":"max","order":"desc","type":"string","script":"'a'"}"#)]
#[case::mode_last(r#"{"script":"'a'","type":"STRING","order":"desc","mode":"max"}"#)]
fn an_entry_is_read(#[case] entry: &str) {
    let spec = read(entry).unwrap();
    assert!(spec.descending && spec.script.unwrap().is_text);
    assert_eq!(spec.mode, Some(SortMode::Max));
}

#[rstest]
#[case::no_type(r#"{"script":"1"}"#, &["Required [type]"])]
#[case::unknown_type(
    r#"{"script":"1","type":"zz"}"#,
    &["[1:33] [_script] failed to parse field [type]", "Unknown ScriptSortType [zz]"]
)]
#[case::mode_after(
    r#"{"script":"1","type":"string","mode":"avg"}"#,
    &["[1:49] [_script] failed to parse field [mode]", "script sort of type [string] doesn't support mode [avg]"]
)]
#[case::mode_before(
    r#"{"mode":"avg","script":"1","type":"string"}"#,
    &[
        "[1:46] [_script] failed to parse field [type]",
        "[1:20] failed to build [_script] after last required field arrived",
        "[1:20] [_script] failed to parse field [mode]",
        "script sort of type [string] doesn't support mode [avg]",
    ]
)]
fn a_refusal_names_its_place(#[case] entry: &str, #[case] expected: &[&str]) {
    assert_eq!(reasons(read(entry).unwrap_err()), expected);
}
