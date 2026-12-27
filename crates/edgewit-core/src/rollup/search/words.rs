//! `query_string` on a rollup index: the fields named in its text, or beside it, are those of a job.

use serde_json::Value;

use super::{
    fields::{Fields, Use},
    refused,
};
use crate::{
    error::IndexError,
    json_tree::Node,
    search::query_string::{
        ast::{self, Occur, Operator},
        syntax,
    },
};

const TERMS: Use = Use::Groups("terms");

/// The body of a `query_string` with the names that `fields` gives its fields.
///
/// # Errors
///
/// `illegal_argument_exception` for a text whose words have no field, or a pattern of fields: a rollup index lacks the
/// mapping of its source.
pub fn rewrite(body: &Node, fields: &mut Fields<'_>) -> Result<Value, IndexError> {
    let mut rewritten = body.to_value();
    let text = rewritten["query"].as_str().unwrap_or_default().to_owned();
    // A text that cannot be read stays as it is, and is refused with the reason later.
    let clauses = syntax::parse(&text, Operator::Or, &|_, _| false).unwrap_or_default();
    let mut found = Found::default();
    found.clauses(&clauses, None);
    let mut replaced = text;
    for field in &found.named {
        let path = fields.path(field, TERMS);
        replaced = rename(&replaced, field, &path);
    }
    rewritten["query"] = replaced.into();
    let beside = |fields: &mut Fields<'_>, given: &mut Value| {
        let text = given.as_str().unwrap_or_default().to_owned();
        let (name, boost) = text.split_once('^').unwrap_or((&text, ""));
        if name.is_empty() || name.contains('*') {
            return false;
        }
        let path = fields.path(name, TERMS);
        *given = if boost.is_empty() {
            path.into()
        } else {
            format!("{path}^{boost}").into()
        };
        true
    };
    let known = match (
        rewritten.get("default_field").is_some(),
        rewritten.get_mut("fields"),
    ) {
        (true, _) => beside(fields, &mut rewritten["default_field"]),
        (_, Some(Value::Array(listed))) => {
            !listed.is_empty() && listed.iter_mut().all(|one| beside(fields, one))
        }
        (_, Some(one)) => beside(fields, one),
        _ => !found.has_bare,
    };
    if known {
        Ok(rewritten)
    } else {
        Err(refused(
            "Edgewit needs the fields of a [query_string] on a rollup index: name them in [query], [default_field] or \
             [fields], without wildcards",
        ))
    }
}

/// `text` with `path` wherever it names `field`.
fn rename(text: &str, field: &str, path: &str) -> String {
    let named = format!("{field}:");
    let mut renamed = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(&named) {
        let (before, after) = rest.split_at(at);
        let is_whole = !before.ends_with(is_named);
        renamed.push(before);
        renamed.push(if is_whole { path } else { field });
        renamed.push(":");
        rest = &after[named.len()..];
    }
    renamed.push(rest);
    // `_exists_:field`, up to the end of the field's name.
    let renamed = renamed.concat();
    let mut parts = renamed.split("_exists_:");
    let mut whole = vec![parts.next().unwrap_or_default()];
    for part in parts {
        whole.push("_exists_:");
        match part.strip_prefix(field) {
            Some(after) if !after.starts_with(is_named) => whole.extend([path, after]),
            _ => whole.push(part),
        }
    }
    whole.concat()
}

/// Whether `one` may be part of a field's name.
fn is_named(one: char) -> bool {
    one.is_alphanumeric() || "._-\\".contains(one)
}

/// The fields that a text names.
#[derive(Default)]
struct Found {
    named: Vec<String>,
    /// Whether it has words without a field.
    has_bare: bool,
}

impl Found {
    fn clauses(&mut self, clauses: &[(Occur, ast::Node)], inherited: Option<&str>) {
        for (_, clause) in clauses {
            match clause {
                ast::Node::Group { field, clauses, .. } => {
                    self.clauses(clauses, field.as_deref().or(inherited));
                }
                ast::Node::Words { .. } => self.field(inherited, None),
                ast::Node::Term { field, text, .. } | ast::Node::Phrase { field, text, .. } => {
                    self.field(field.as_deref().or(inherited), Some(text));
                }
                ast::Node::Pattern { field, .. }
                | ast::Node::Regex { field, .. }
                | ast::Node::Fuzzy { field, .. }
                | ast::Node::Range { field, .. }
                | ast::Node::Exists { field, .. } => {
                    self.field(field.as_deref().or(inherited), None);
                }
            }
        }
    }

    fn field(&mut self, name: Option<&str>, text: Option<&str>) {
        let name = match (name, text) {
            (Some("_exists_"), Some(field)) => Some(field),
            _ => name,
        };
        match name {
            Some("*") => {}
            Some(name) if self.named.iter().any(|named| named == name) => {}
            Some(name) => self.named.push(name.to_owned()),
            None => self.has_bare = true,
        }
    }
}

#[cfg(test)]
mod tests;
