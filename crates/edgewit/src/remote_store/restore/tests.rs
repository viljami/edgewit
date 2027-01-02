use rstest::rstest;

use super::*;

#[rstest]
#[case::a_list(r#"{"indices":["a","b*"]}"#, &["a", "b*"])]
#[case::a_string(r#"{"indices":"a,b"}"#, &["a", "b"])]
#[case::a_list_in_a_list_is_one_name(r#"{"indices":["a,b","c"]}"#, &["a,b", "c"])]
fn a_body_names_indices(#[case] body: &str, #[case] names: &[&str]) {
    assert_eq!(parse(body.as_bytes()).unwrap(), names);
}

#[rstest]
#[case::empty("  ")]
#[case::no_key("{}")]
#[case::no_name(r#"{"indices":[]}"#)]
#[case::a_list("[]")]
fn a_body_must_name_indices(#[case] body: &str) {
    let refused = parse(body.as_bytes()).unwrap_err();
    assert_eq!(refused.reason, "Validation Failed: 1: indices are missing;");
}

#[rstest]
#[case::all_closed(&[true, true], true)]
#[case::one_open(&[true, false], false)]
fn shards_of_closed_indices_alone_are_replaced(#[case] closed: &[bool], #[case] may: bool) {
    let meta = |closed: &bool| {
        let mut meta = IndexMeta::new("a").unwrap();
        meta.closed = *closed;
        meta
    };
    let indices: Vec<IndexMeta> = closed.iter().map(meta).collect();
    assert_eq!(check_closed(&indices).is_ok(), may);
}
