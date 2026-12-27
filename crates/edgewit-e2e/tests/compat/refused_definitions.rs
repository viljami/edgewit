//! Templates, settings and mappings that OpenSearch 3.10.1 refuses: the whole error, with every cause.
//! <https://docs.opensearch.org/3.10/im-plugin/index-templates/>

use serde_json::Value;

use crate::call::call;

/// Edgewit's own tests hold its parsers against the same list: what is made, its name, its body and the error.
const LIST: &str = include_str!("../../../edgewit-core/src/template/tests/refused.json");

/// The error with all that it stands for and that caused it.
pub fn told(error: &Value) -> String {
    let at = error
        .get("line")
        .map(|line| format!("@{line}:{}", error["col"]));
    let (kind, reason) = (&error["type"], &error["reason"]);
    let mut told = format!(
        "{}{} {}",
        kind.as_str().unwrap_or_default(),
        at.unwrap_or_default(),
        reason.as_str().unwrap_or_default()
    );
    for other in error["suppressed"].as_array().into_iter().flatten() {
        told.push_str(" + ");
        told.push_str(&self::told(other));
    }
    if let Some(cause) = error.get("caused_by") {
        told.push_str(" <- ");
        told.push_str(&self::told(cause));
    }
    told
}

#[tokio::test]
async fn templates_settings_and_mappings() {
    let list: Vec<[String; 4]> = serde_json::from_str(LIST).unwrap();
    let mut others = Vec::new();
    for [kind, name, body, expected] in &list {
        let name = name
            .replace(' ', "%20")
            .replace('#', "%23")
            .replace(',', "%2C");
        let path = match kind.as_str() {
            "index" => "_index_template/",
            "component" => "_component_template/",
            "legacy" => "_template/",
            _ => "",
        };
        let (status, answer) = call("PUT", &format!("/{path}{name}"), Some(body)).await;
        let shown = told(&answer["error"]);
        if status != 400 || shown != *expected {
            others.push(format!("{kind} {body}\n  {expected}\n  {status} {shown}"));
        }
    }
    assert!(others.is_empty(), "{}", others.join("\n"));
}
