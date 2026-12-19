//! Document- and field-level security as the roles state them: the `dls` queries and `fls` rules that apply to one
//! index, still as text. The server parses the queries with its query parser and applies both to searches and gets.
//! <https://docs.opensearch.org/latest/security/access-control/document-level-security/>
//! <https://docs.opensearch.org/latest/security/access-control/field-level-security/>

use crate::user::User;

/// A query no document matches: what a `dls` query with a variable the user has no value for becomes.
pub const MATCH_NONE: &str = r#"{"bool":{"must_not":[{"match_all":{}}]}}"#;

/// What document- and field-level security leave of one index.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Restriction {
    /// `dls` queries, as JSON: a document is shown when any one matches. Empty: every document is shown.
    pub queries: Vec<String>,
    /// `fls` rules, one per grant: a field is shown when any one rule shows it. Empty: every field is shown.
    pub fields: Vec<Vec<String>>,
}

impl Restriction {
    /// Whether it restricts nothing.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.queries.is_empty() && self.fields.is_empty()
    }
}

/// Fills a `dls` query's variables: `${user.name}` and `${user_name}`, `${user.roles}` (the backend roles, comma
/// separated) and `${attr.internal.<name>}` (an internal user's attribute). Each value is escaped as the inside of a
/// JSON string, so a name with a quote cannot change the query's shape. A query with a variable that has no value
/// matches nothing ([`MATCH_NONE`]).
#[must_use]
pub fn substitute(query: &str, user: &User) -> String {
    if !query.contains("${") {
        return query.to_owned();
    }
    let roles = user.backend_roles.join(",");
    let mut variables = vec![
        ("${user.name}".to_owned(), user.name.as_str()),
        ("${user_name}".to_owned(), user.name.as_str()),
        ("${user.roles}".to_owned(), roles.as_str()),
    ];
    variables.extend(
        user.attributes
            .iter()
            .map(|(name, value)| (format!("${{attr.internal.{name}}}"), value.as_str())),
    );
    let mut out = query.to_owned();
    for (variable, value) in variables {
        if out.contains(&variable) {
            out = out.replace(&variable, &escape(value));
        }
    }
    if out.contains("${") {
        return MATCH_NONE.to_owned();
    }
    out
}

/// `value` as the inside of a JSON string.
fn escape(value: &str) -> String {
    let quoted = serde_json::Value::String(value.to_owned()).to_string();
    quoted[1..quoted.len() - 1].to_owned()
}

#[cfg(test)]
mod tests;
