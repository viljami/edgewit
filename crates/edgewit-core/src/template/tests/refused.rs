//! Templates and index bodies that OpenSearch 3.10.1 refuses, each with its whole error. The compat test
//! `refused_definitions` holds OpenSearch and Edgewit against the same list.

use crate::{
    create_body::CreateBody,
    error::IndexError,
    template::{self, Templates, component, legacy},
};

/// What is made, its name, its body and the error.
type Refusal = (String, String, String, String);

fn error(components: &Templates, kind: &str, name: &str, body: &[u8]) -> Option<IndexError> {
    match kind {
        "index" => template::parse(name, body)
            .and_then(|parsed| components.check_composed(name, &parsed))
            .err(),
        "component" => component::parse(name, body).err(),
        "legacy" => legacy::parse(name, body, 0).err(),
        _ => CreateBody::parse(body).err(),
    }
}

/// The error with all that it stands for and that caused it.
fn told(error: &IndexError) -> String {
    let detail = error.detail.as_deref();
    let at = detail
        .and_then(|detail| detail.position)
        .map(|pos| format!("@{}:{}", pos.line, pos.col))
        .unwrap_or_default();
    let mut told = format!("{}{at} {}", error.kind.as_str(), error.reason);
    for other in detail.iter().flat_map(|detail| &detail.suppressed) {
        told.push_str(" + ");
        told.push_str(&self::told(other));
    }
    let cause = detail.and_then(|detail| detail.caused_by.as_ref().or(detail.cause.as_ref()));
    if let Some(cause) = cause {
        told.push_str(" <- ");
        told.push_str(&self::told(cause));
    }
    told
}

#[test]
fn definitions_are_refused_in_the_words_of_opensearch() {
    let list: Vec<Refusal> = serde_json::from_str(include_str!("refused.json")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let components = Templates::components(dir.path());
    let others: Vec<String> = list
        .iter()
        .map(|(kind, name, body, expected)| {
            let error = error(&components, kind, name, body.as_bytes());
            let shown = error.map_or_else(|| "accepted".to_owned(), |error| told(&error));
            (kind, body, expected, shown)
        })
        .filter(|(_, _, expected, shown)| *expected != shown)
        .map(|(kind, body, expected, shown)| format!("{kind} {body}\n  {expected}\n  {shown}"))
        .collect();
    assert!(others.is_empty(), "{}", others.join("\n"));
}
