//! `error_trace`: each error says where in the code it comes from. Edgewit gives the first line that OpenSearch 3.10.1
//! gives, and has no stack after it.
//! <https://docs.opensearch.org/3.10/api-reference/common-parameters/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
};

/// Leaves of each `stack_trace` in `value` its first line.
fn first_lines(value: &mut Value) {
    match value {
        Value::Object(parts) => {
            for (name, part) in parts {
                match part.as_str() {
                    Some(trace) if name == "stack_trace" => {
                        *part = trace.lines().next().unwrap_or_default().into();
                    }
                    _ => first_lines(part),
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(first_lines),
        _ => {}
    }
}

#[tokio::test]
async fn errors_with_their_traces() {
    let name = unique_name("error-trace");
    put_index(
        &name,
        Some(&json!({"mappings": {"properties": {"n": {"type": "integer"}}}})),
    )
    .await;
    let mut out = Vec::new();
    for (method, path, body) in [
        ("GET", "/{index}-none?error_trace", None),
        (
            "GET",
            "/{index}-none?error_trace=true&filter_path=error.type",
            None,
        ),
        ("GET", "/{index}-none?error_trace=false", None),
        ("GET", "/{index}/_search?error_trace=yes", None),
        ("GET", "/{index}/_search?error_trace=true&size=0", None),
        (
            "POST",
            "/{index}/_search?error_trace=true",
            Some(r#"{"sort": ["none"]}"#),
        ),
        ("POST", "/_msearch?error_trace=true", None),
    ] {
        let path = path.replace("{index}", &name);
        let (status, mut answer) = call(method, &path, body).await;
        first_lines(&mut answer);
        if answer["error"]["failed_shards"].is_array() {
            // Both name the node, and OpenSearch words this line apart from the others.
            let error = answer["error"].as_object_mut().unwrap();
            error.retain(|name, _| !["failed_shards", "stack_trace"].contains(&name.as_str()));
        }
        answer.as_object_mut().unwrap().remove("took");
        let uuid = answer["error"]["root_cause"][0]["index_uuid"]
            .as_str()
            .unwrap_or("{uuid}")
            .to_owned();
        let answer = answer
            .to_string()
            .replace(&name, "{index}")
            .replace(&uuid, "{uuid}");
        out.push(format!(
            "{}: {} {answer}",
            path.replace(&name, "{index}"),
            status.as_u16()
        ));
    }
    delete_index_quietly(&name).await;
    assert_json_snapshot!(out);
}
