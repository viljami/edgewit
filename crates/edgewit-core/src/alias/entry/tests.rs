use crate::{alias::actions::parse_actions, error::told::told};

/// Bodies of `POST /_aliases` with OpenSearch 3.10.1's answer: `ok`, or the error with its causes and the places they
/// name. The compat tests ask OpenSearch the same list again.
const LIST: &str = include_str!("read.json");

#[test]
fn an_action_is_read_as_listed() {
    let list: Vec<[String; 2]> = serde_json::from_str(LIST).unwrap();
    let mut others = Vec::new();
    for [body, expected] in &list {
        let found =
            parse_actions(body.as_bytes()).map_or_else(|error| told(&error), |_| "ok".into());
        if found != *expected {
            others.push(format!("{body}\n  {expected}\n  {found}"));
        }
    }
    assert!(others.is_empty(), "{}", others.join("\n"));
}
