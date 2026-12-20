//! `simple_query_string` (OpenSearch Dashboards' saved-object search): the simple syntax (`+` and, `|` or, `-` not,
//! `"phrase"`, `prefix*`, parentheses), which never fails on its input. Edgewit rewrites it into the Lucene syntax
//! of `query_string`, escaping what the simple syntax reads as plain text, and runs it as `query_string` does.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/simple-query-string/>

use serde_json::Value;

use super::{
    full_text::{no_null, text},
    multi_match,
    query::{Query, boost, object, unsupported},
    query_string::{QueryString, operator},
};
use crate::{error::IndexError, json_tree::Node};

/// Parses `{"simple_query_string": {"query": "...", ...}}`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for a missing query or an unknown parameter.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let mut parsed = QueryString::from_url("", None, operator("or")?);
    let mut query = None;
    for param in object("simple_query_string", body)? {
        let value = no_null("simple_query_string", param)?;
        match param.name.as_str() {
            "query" => query = Some(text(value)),
            "fields" => parsed.fields = multi_match::field_list(value)?,
            "default_operator" => parsed.default_operator = operator(&text(value))?,
            "analyzer" => parsed.analyzer = Some(text(value)),
            "lenient" => parsed.lenient = Some(value.to_value() == Value::Bool(true)),
            "minimum_should_match" => parsed.minimum_should_match = Some(text(value)),
            "boost" => parsed.boost = boost("simple_query_string", value)?,
            "_name"
            | "analyze_wildcard"
            | "auto_generate_synonyms_phrase_query"
            | "flags"
            | "fuzzy_max_expansions"
            | "fuzzy_prefix_length"
            | "fuzzy_transpositions"
            | "quote_field_suffix" => {}
            _ => return Err(unsupported("simple_query_string", param)),
        }
    }
    let Some(query) = query else {
        return Err(IndexError::parsing(
            "[simple_query_string] query text missing",
            body.end,
        ));
    };
    parsed.query = lucene(&query);
    parsed.simple = true;
    Ok(Query::QueryString(parsed))
}

/// One piece of a simple query.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Item {
    /// A word, already escaped for Lucene, with a trailing `*` kept.
    Word(String),
    Phrase(String),
    And,
    Or,
    Not,
    Open,
    Close,
}

/// The simple query `simple` in Lucene's syntax.
#[must_use]
pub fn lucene(simple: &str) -> String {
    let mut out = String::new();
    // Whether the last thing written can end an operand, so an operator may follow.
    let mut operand = false;
    let mut pending: Option<&str> = None;
    let mut depth = 0_usize;
    for item in items(simple) {
        match item {
            Item::And if operand => pending = Some(" AND "),
            Item::Or if operand => pending = Some(" OR "),
            Item::Close if depth > 0 && operand => {
                out.push(')');
                depth -= 1;
                pending = None;
            }
            Item::And | Item::Or | Item::Close => {}
            item => {
                if operand {
                    out.push_str(pending.take().unwrap_or(" "));
                }
                operand = matches!(item, Item::Word(_) | Item::Phrase(_));
                match item {
                    Item::Word(word) => out.push_str(&word),
                    Item::Phrase(phrase) => {
                        out.push('"');
                        out.push_str(&phrase);
                        out.push('"');
                    }
                    Item::Not => out.push('-'),
                    _ => {
                        out.push('(');
                        depth += 1;
                    }
                }
                continue;
            }
        }
        if matches!(item, Item::Close) {
            operand = true;
        }
    }
    // An open group or a trailing `-` without its operand.
    while out.ends_with('-') || out.ends_with('(') {
        if out.ends_with('(') {
            depth -= 1;
        }
        out.pop();
        out.truncate(out.trim_end().len());
    }
    out.extend(std::iter::repeat_n(')', depth));
    out
}

/// The pieces of `simple`.
fn items(simple: &str) -> Vec<Item> {
    let mut items = Vec::new();
    let mut chars = simple.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            c if c.is_whitespace() => {}
            '+' => items.push(Item::And),
            '|' => items.push(Item::Or),
            '-' => items.push(Item::Not),
            '(' => items.push(Item::Open),
            ')' => items.push(Item::Close),
            '"' => {
                let mut phrase = String::new();
                for c in chars.by_ref() {
                    if c == '"' {
                        break;
                    }
                    if c == '\\' {
                        phrase.push('\\');
                    }
                    phrase.push(c);
                }
                if !phrase.trim().is_empty() {
                    items.push(Item::Phrase(phrase));
                }
            }
            first => {
                let mut word = String::new();
                let mut next = Some(first);
                while let Some(c) = next {
                    if c.is_whitespace() || matches!(c, '+' | '|' | '(' | ')' | '"') {
                        break;
                    }
                    let last = chars.peek().is_none_or(|after| {
                        after.is_whitespace() || matches!(after, '+' | '|' | '(' | ')' | '"')
                    });
                    if !(c == '*' && last) && "\\+-&|!(){}[]^\"~*?:/=<>".contains(c) {
                        word.push('\\');
                    }
                    word.push(c);
                    if last {
                        break;
                    }
                    next = chars.next();
                }
                if matches!(word.as_str(), "AND" | "OR" | "NOT") {
                    word.insert(0, '\\');
                }
                items.push(Item::Word(word));
            }
        }
    }
    items
}

#[cfg(test)]
mod tests;
