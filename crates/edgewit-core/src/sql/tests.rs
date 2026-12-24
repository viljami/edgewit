use serde_json::json;

use super::{Failure, SqlError};

#[test]
fn an_engine_error_is_wrapped_as_the_sql_plugin_wraps_it() {
    let error = SqlError::engine(&Failure {
        status: 404,
        kind: "index_not_found_exception".to_owned(),
        reason: "no such index [nope]".to_owned(),
        index: Some("nope".to_owned()),
    });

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
