use std::collections::BTreeMap;

use serde_json::json;

use super::{field_not_found, jdbc, syntax, type_name};
use crate::{mapping::FieldType, sql::rows::Column};

#[test]
fn errors_read_as_the_plugin_writes_them() {
    assert_eq!(
        syntax("bogus", "source=a | bogus").render(),
        json!({"error": {
            "reason": "Invalid Query",
            "details": "[bogus] is not a valid term at this part of the query: 'source=a | bogus' <-- HERE.",
            "type": "SyntaxCheckException",
        }, "status": 400})
    );
    assert_eq!(field_not_found("x").reason, "Field [x] not found.");
}

#[test]
fn jdbc_names_ppl_types_and_has_no_status() {
    let columns = [
        Column::plain("k", FieldType::Keyword),
        Column::plain("n", FieldType::Long),
        Column::plain("i", FieldType::Integer),
        Column::plain("o", FieldType::Object(BTreeMap::default())),
    ];

    assert_eq!(
        jdbc(
            &columns,
            &[vec![json!("a"), json!(1), json!(2), json!(null)]]
        ),
        json!({
            "schema": [
                {"name": "k", "type": "string"}, {"name": "n", "type": "bigint"},
                {"name": "i", "type": "int"}, {"name": "o", "type": "struct"},
            ],
            "datarows": [["a", 1, 2, null]], "total": 1, "size": 1,
        })
    );
    assert_eq!(type_name(&FieldType::Date(None).into()), "timestamp");
}
