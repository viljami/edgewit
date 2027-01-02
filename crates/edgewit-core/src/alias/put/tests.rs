//! The alias that a request alone puts on indices, by its path and its body, compared with OpenSearch 3.10.1. The
//! compatibility tests send the same list.

use serde_json::{Map, Value, json};

use super::read;
use crate::{
    alias::actions::apply,
    catalog::{IndexMeta, Indices},
    error::{IndexError, told::listed},
};

/// What the request leaves on the indices `ID-a` and `ID-b`.
fn put(path: &str, body: &str) -> Result<Value, IndexError> {
    let metas = ["ID-a", "ID-b"].map(|name| {
        let mut meta = IndexMeta::new("x").unwrap();
        name.clone_into(&mut meta.name);
        (name.to_owned(), meta)
    });
    let mut indices: Indices = metas.into_iter().collect();
    let parts: Vec<&str> = path.split('/').skip(1).collect();
    let kind = parts.iter().position(|part| part.starts_with("_alias"));
    let kind = kind.unwrap();
    let index = kind.checked_sub(1).map(|at| parts[at]);
    let action = read(index, parts.get(kind + 1).copied(), body.as_bytes())?;
    apply(&mut indices, &[action], |_| Ok(()), |_| Ok(()))?;
    let with_aliases = indices.values().filter(|meta| !meta.aliases.is_empty());
    let shown = with_aliases.map(|meta| {
        let aliases = meta.aliases.iter();
        let aliases: Map<String, Value> = aliases
            .map(|(name, alias)| (name.clone(), alias.render()))
            .collect();
        (meta.name.clone(), aliases.into())
    });
    Ok(Value::Object(shown.collect()))
}

#[test]
fn an_alias_is_put_as_listed() {
    let cases: Vec<(String, String, Value)> =
        serde_json::from_str(include_str!("requests.json")).unwrap();
    let mut wrong = Vec::new();
    for (path, body, expected) in cases {
        let got = put(&path, &body).unwrap_or_else(|error| listed(&error));
        if got != expected {
            wrong.push(json!({"path": path, "body": body, "got": got, "expected": expected}));
        }
    }
    assert!(wrong.is_empty(), "{:#}", Value::Array(wrong));
}
