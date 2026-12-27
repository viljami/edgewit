use rstest::rstest;
use serde_json::json;

use super::*;

/// The fields of `{"f": value}`.
fn read<T>(value: &Value, read: impl Fn(&Fields<'_>) -> Result<Option<T>, Refusal>) -> Option<T> {
    let body = json!({"f": value});
    let fields = Fields::of("p", &body, &["f"]).expect("the fields");
    read(&fields).unwrap_or_default()
}

#[rstest]
#[case::yes(json!(true), Some(true))]
#[case::no(json!(false), Some(false))]
#[case::the_word_yes(json!("true"), Some(true))]
#[case::the_word_no(json!("false"), Some(false))]
#[case::another(json!(1), None)]
fn a_choice_may_be_a_word(#[case] value: Value, #[case] expected: Option<bool>) {
    assert_eq!(read(&value, |fields| fields.boolean("f")), expected);
}

#[rstest]
#[case::texts(json!(["a", "b"]), Some(vec!["a", "b"]))]
#[case::one(json!("a"), Some(vec!["a"]))]
#[case::a_number(json!(5), Some(vec!["5"]))]
#[case::another(json!([{}]), None)]
fn one_text_is_a_list_too(#[case] value: Value, #[case] expected: Option<Vec<&str>>) {
    let found = read(&value, |fields| fields.texts("f"));
    let expected = expected.map(|texts| texts.into_iter().map(str::to_owned).collect());
    assert_eq!(found, expected);
}

#[rstest]
#[case::many(json!([{}, 5]), Some(2))]
#[case::one(json!({}), Some(1))]
#[case::another(json!(5), None)]
fn one_object_is_a_list_too(#[case] value: Value, #[case] expected: Option<usize>) {
    let count = read(&value, |fields| Ok(fields.values("f")?.map(<[Value]>::len)));
    assert_eq!(count, expected);
}
