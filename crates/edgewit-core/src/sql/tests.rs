use serde_json::json;

use super::SqlError;
use crate::error::IndexError;

#[test]
fn an_engine_error_is_wrapped_as_the_sql_plugin_wraps_it() {
    let error = SqlError::engine(&IndexError::not_found("nope"), 404);

    assert_eq!(
        error.render(),
        json!({"error": {
            "reason": "Error occurred in OpenSearch engine: no such index [nope]",
            "details": "[nope] IndexNotFoundException[no such index [nope]]\nFor more details, please send request for Json format to see the raw response from OpenSearch engine.",
            "type": "IndexNotFoundException",
        }, "status": 404})
    );
}

#[test]
fn a_parser_error_names_the_token_and_the_place_after_it() {
    assert_eq!(
        SqlError::parser("FROM", 11).render(),
        json!({"error": {"reason": "Invalid SQL query", "details": "ERROR. token : FROM, pos : 11",
                         "type": "ParserException"}, "status": 400})
    );
}
