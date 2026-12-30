use rstest::rstest;
use serde_json::{Value as Json, json};

use super::*;
use crate::{json_tree::parse, painless::read};

/// The formula `source` with `params`.
fn formula(source: &str, params: &Json, context: For) -> NumberScript {
    let script = json!({"source": source, "lang": "expression", "params": params});
    let script = read(&parse(&script.to_string()).unwrap()).ok().unwrap();
    NumberScript::on(&script, context, &Shelf::default()).unwrap()
}

fn vars() -> Vec<Var> {
    vec![("a".to_owned(), Some(3.0)), ("s>x".to_owned(), None)]
}

#[test]
fn a_formula_takes_params_and_the_numbers_of_a_bucket() {
    let script = formula("a * k + b", &json!({"k": 2, "a": 100}), For::BucketScript);
    assert_eq!(script.value(&vars()[..1]), Ok(Some(6.0)));
}

#[rstest]
#[case::one("a == 3", true)]
#[case::two("a - 1", false)]
#[case::none("a > 3", false)]
fn a_formula_keeps_a_bucket_with_1(#[case] source: &str, #[case] is_kept: bool) {
    let script = formula(source, &json!({}), For::BucketSelector);
    assert_eq!(script.keeps(&vars()[..1]), Ok(is_kept));
}

#[rstest]
#[case::unread_param("a", json!({"k": 1}), 1, "The variable [k] does not exist in the executable expressions script.")]
#[case::unread_path("1", json!({}), 1, "The variable [a] does not exist in the executable expressions script.")]
#[case::text("a + k", json!({"k": "x"}), 1, "Executable expressions scripts can only process numbers.  The variable [k] is not a number.")]
#[case::no_value("s>x", json!({"s": 1, "x": 1}), 2, "The variable [a] does not exist in the executable expressions script.")]
fn a_formula_reads_all_that_it_gets(
    #[case] source: &str,
    #[case] params: Json,
    #[case] count: usize,
    #[case] why: &str,
) {
    let script = formula(source, &params, For::BucketScript);
    let error = script.value(&vars()[..count]).unwrap_err();
    let class = "org.apache.lucene.expressions.js.JavascriptCompiler$CompiledExpression";
    assert_eq!(error.reason, format!("Error using {class}. {why}"));
}
