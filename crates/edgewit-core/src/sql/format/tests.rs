use rstest::rstest;
use serde_json::{Value, json};

use super::{Format, csv, raw};
use crate::{mapping::FieldType, sql::rows::Column};

fn columns() -> Vec<Column> {
    vec![
        Column {
            name: "k".into(),
            alias: Some("key".into()),
            kind: FieldType::Keyword,
            computed: None,
        },
        Column {
            name: "n".into(),
            alias: None,
            kind: FieldType::Long,
            computed: None,
        },
    ]
}

fn rows() -> Vec<Vec<Value>> {
    vec![
        vec![json!("x,y \"q\""), json!(-3)],
        vec![json!({"x": "p"}), Value::Null],
    ]
}

#[test]
fn csv_quotes_and_sanitizes_cells() {
    assert_eq!(
        csv(&columns(), &rows(), true),
        "key,n\n\"x,y \"\"q\"\"\",'-3\n{x=p},"
    );
    assert_eq!(
        csv(&columns(), &rows(), false),
        "key,n\n\"x,y \"\"q\"\"\",-3\n{x=p},"
    );
}

#[test]
fn raw_separates_with_pipes() {
    assert_eq!(
        raw(&columns(), &rows()),
        "key|n\n\"x,y \"\"q\"\"\"|-3\n{x=p}|"
    );
}

#[rstest]
#[case::default(None, true)]
#[case::csv(Some("CSV"), true)]
#[case::json(Some("json"), false)]
#[case::unknown(Some("xml"), false)]
fn formats_are_named(#[case] name: Option<&str>, #[case] known: bool) {
    assert_eq!(Format::named(name).is_ok(), known);
}
