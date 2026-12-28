use rstest::rstest;

use super::{Function, NUMBER, resolve};
use crate::{
    mapping::FieldType,
    sql::{expression::Dialect, kind::Kind},
};

fn kinds(names: &[&str]) -> Vec<Kind> {
    names
        .iter()
        .map(|name| Kind::of_core(name).unwrap_or(Kind::Undefined))
        .collect()
}

#[rstest]
#[case::the_type_itself(NUMBER, &["FLOAT"], Some(vec!["FLOAT"]))]
#[case::the_first_for_null(NUMBER, &["NULL"], Some(vec!["BYTE"]))]
#[case::none_for_text(NUMBER, &["STRING"], None)]
#[case::none_for_two(NUMBER, &["LONG", "LONG"], None)]
#[case::the_nearest("{[DOUBLE,DOUBLE],[LONG,LONG]}", &["INTEGER", "LONG"], Some(vec!["LONG", "LONG"]))]
#[case::the_first_of_equals("{[DATE],[TIME]}", &["STRING"], Some(vec!["DATE"]))]
#[case::the_last_repeats("{[STRING,INTEGER...]}", &["STRING", "INTEGER", "INTEGER"], Some(vec!["STRING", "INTEGER", "INTEGER"]))]
#[case::the_last_at_least_once("{[STRING,INTEGER...]}", &["STRING"], None)]
#[case::nothing_for_nothing("{[]}", &[], Some(vec![]))]
fn arguments_meet_the_nearest_signature(
    #[case] takes: &'static str,
    #[case] got: &[&str],
    #[case] expected: Option<Vec<&str>>,
) {
    assert_eq!(resolve(takes, &kinds(got)), expected);
}

#[test]
fn functions_have_several_names() {
    let names = |name: &str| Function::named(name, Dialect::Ppl).map(|function| function.names);

    assert_eq!(names("ceil"), names("ceiling"));
    assert!(names("ceil").is_some());
    assert_eq!(names("CEIL"), None);
    assert_eq!(Kind::from(FieldType::Keyword).core(), "STRING");
}

/// Calls and what OpenSearch 3.10.1 answers.
const CALLS: &[(&str, &str)] = &[
    (
        "max(ts, ts)",
        r#"timestamp {"each":["2024-01-02 03:04:05","2024-07-02 13:04:05.123",null]}"#,
    ),
    (
        "max(ip, ip)",
        r#"ip {"each":["10.1.1.1","192.168.0.1",null]}"#,
    ),
    (
        "max(ts, 1)",
        r#"string {"each":["2024-01-02 03:04:05","2024-07-02 13:04:05.123",1]}"#,
    ),
    ("max(true, 1, 'a')", "string true"),
    ("max(true, 1)", "boolean true"),
    ("max(true, false)", "boolean true"),
];

#[test]
fn the_largest_of_several_types_has_the_type_that_holds_it() {
    crate::sql::expression::tests::answers::calls(CALLS);
}
