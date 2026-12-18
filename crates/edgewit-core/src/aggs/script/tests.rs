use std::collections::HashMap;

use rstest::rstest;

use super::{Expr, parse};
use crate::json_tree;

fn script(source: &str) -> Result<(Expr, HashMap<String, f64>), crate::error::IndexError> {
    parse(
        "bucket_script",
        &json_tree::parse(&serde_json::to_string(source).unwrap()).unwrap(),
    )
}

#[rstest]
#[case::grafana("params.var1 * 2", 21.0)]
#[case::precedence("params.var1 + params.var2 * 2 - 1", 17.5)]
#[case::parentheses("(params.var1 + params.var2) / 2", 7.25)]
#[case::unary_and_return("return -params.var2 % 3;", -1.0)]
#[case::double_suffix("1.5d * 2", 3.0)]
#[case::timeline_single_path("_value", 3.0)]
#[case::single_path_arithmetic("_value * params.var2", 12.0)]
fn arithmetic_on_params(#[case] source: &str, #[case] expected: f64) {
    let (expr, _) = script(source).unwrap();
    let params = HashMap::from([
        ("var1".to_owned(), 10.5),
        ("var2".to_owned(), 4.0),
        ("_value".to_owned(), 3.0),
    ]);
    assert!(
        (expr.eval(&params, &[]) - expected).abs() < 1e-9,
        "{source}"
    );
}

#[test]
fn moving_functions_run_on_values() {
    let (expr, _) =
        script("MovingFunctions.stdDev(values, MovingFunctions.unweightedAvg(values))").unwrap();
    assert!(
        (expr.eval(&HashMap::new(), &[2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0]) - 2.0).abs() < 1e-9
    );
    let (expr, _) = script("MovingFunctions.max(values)").unwrap();
    assert!(expr.eval(&HashMap::new(), &[]).is_nan());
}

#[rstest]
#[case::method_call("params.a.size()")]
#[case::unknown_function("MovingFunctions.holt(values, 0.5, 0.5)")]
#[case::statement("double x = 1; return x")]
#[case::comparison("params.a > 1 ? 1 : 0")]
fn other_painless_is_refused(#[case] source: &str) {
    let err = script(source).unwrap_err();
    assert!(
        err.reason.contains("is not supported by Edgewit"),
        "{}",
        err.reason
    );
}

#[test]
fn an_object_script_brings_its_params() {
    let node =
        json_tree::parse(r#"{"source":"params.a * params.k","lang":"painless","params":{"k":3}}"#)
            .unwrap();
    let (expr, params) = parse("bucket_script", &node).unwrap();
    let mut vars = params.clone();
    vars.insert("a".to_owned(), 2.0);
    assert!((expr.eval(&vars, &[]) - 6.0).abs() < 1e-9);
}
