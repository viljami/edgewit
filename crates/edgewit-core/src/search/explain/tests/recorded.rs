//! What OpenSearch 3.10.1 said of the clauses of queries.

use rstest::rstest;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::search::tests::recorded::Texts;

#[derive(Deserialize)]
struct Recorded {
    properties: Value,
    documents: Vec<Value>,
    answers: Vec<Answer>,
}

#[derive(Deserialize)]
struct Answer {
    query: Value,
    id: String,
    shown: Vec<String>,
}

/// `description` without numbers of documents, which are not OpenSearch's.
fn stable(description: &str) -> String {
    let cut = |start: usize, end: &str| {
        let rest = &description[start..];
        let end = rest.find(end).unwrap();
        format!("{}{}", &description[..start], &rest[end..])
    };
    if let Some(at) = description.find(" from 0 to ") {
        return cut(at, ", using");
    }
    if let Some((said, _)) = description.split_once(" match id ") {
        return format!("{said} match id");
    }
    match description.rfind(" in ") {
        Some(at) if description.starts_with("weight(") => cut(at, ")"),
        _ => description.to_owned(),
    }
}

/// A line for each part of `explanation`, but for those of the score of a word.
fn lines(explanation: &Value, depth: usize, out: &mut Vec<String>) {
    let description = explanation["description"].as_str().unwrap();
    let value = &explanation["value"];
    let indent = " ".repeat(depth);
    out.push(format!("{indent}{value} {}", stable(description)));
    if !description.starts_with("score(") {
        for detail in explanation["details"].as_array().unwrap() {
            lines(detail, depth + 1, out);
        }
    }
}

#[rstest]
#[case::clauses(include_str!("clauses.json"))]
#[case::objects(include_str!("objects.json"))]
fn every_clause_is_named(#[case] recorded: &str) {
    let recorded: Recorded = serde_json::from_str(recorded).unwrap();
    let body = json!({"mappings": {"properties": recorded.properties}});
    let texts = Texts::new(&body, &[], &[]);
    for (id, document) in recorded.documents.iter().enumerate() {
        texts.write(&id.to_string(), document);
    }
    for Answer { query, id, shown } in &recorded.answers {
        let mut found = Vec::new();
        lines(&texts.explained(query, id).1, 0, &mut found);
        assert_eq!(&found, shown, "{query} of {id}");
    }
}
