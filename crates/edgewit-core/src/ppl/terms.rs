//! The words that a PPL query searches for beside its source (ADR 0485): `source=logs error status>=500`. They become a
//! `query_string`, written as OpenSearch writes it, since what it finds follows from that text.
//! <https://docs.opensearch.org/3.10/sql-and-ppl/ppl/commands/search/>

use crate::{
    mapping::{FieldType, Mappings},
    sql::{
        expression::{
            Expr,
            full_text::{FullText, Function},
        },
        rows,
    },
};

/// What a `query_string` reads as more than itself. `*` and `?` are for the reader.
const SPECIAL: &str = "+-&|!(){}[]^\"~:/";

/// A value that is searched for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Value {
    pub text: String,
    /// Whether it was written in quotes.
    pub is_quoted: bool,
    /// Whether it is a number, which goes into the text as it is.
    pub is_number: bool,
}

/// How a field is compared with a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comparison {
    Equal,
    NotEqual,
    Less,
    AtMost,
    Greater,
    AtLeast,
}

/// One term, or terms that are joined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Term {
    /// In any field.
    Anywhere(Value),
    Field(String, Comparison, Value),
    OneOf(String, Vec<Value>),
    Not(Box<Term>),
    Both(Box<Term>, Box<Term>),
    Either(Box<Term>, Box<Term>),
    /// In parentheses.
    Group(Box<Term>),
}

/// What a field takes for a word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Reads {
    /// Words of a text.
    Words,
    /// A keyword, whole.
    Whole,
    Other,
}

impl Reads {
    fn of(field: &str, mappings: &Mappings) -> Self {
        match rows::known(field, mappings) {
            Some(FieldType::Text(_)) => Self::Words,
            Some(FieldType::Keyword) => Self::Whole,
            _ => Self::Other,
        }
    }
}

/// The condition that a document has all of `terms`, on an index with `mappings`.
#[must_use]
pub fn condition(terms: &[Term], mappings: &Mappings) -> Option<Expr> {
    let query = match terms {
        [] => return None,
        [term] => term.written(mappings),
        terms => {
            let terms = terms.iter();
            let terms: Vec<String> = terms
                .map(|term| in_parentheses(&term.written(mappings)))
                .collect();
            terms.join(" AND ")
        }
    };
    Some(Expr::FullText(Box::new(FullText {
        function: Function::QueryString,
        name: "query_string".to_owned(),
        field: None,
        fields: Vec::new(),
        query,
        options: Vec::new(),
        weight: None,
    })))
}

fn in_parentheses(text: &str) -> String {
    format!("({text})")
}

impl Term {
    /// Gives each field the name that `known` has for it.
    pub fn rename(&mut self, known: &dyn Fn(&str) -> Option<String>) {
        match self {
            Self::Anywhere(_) => (),
            Self::Field(field, ..) | Self::OneOf(field, _) => {
                if let Some(name) = known(field) {
                    *field = name;
                }
            }
            Self::Not(term) | Self::Group(term) => term.rename(known),
            Self::Both(left, right) | Self::Either(left, right) => {
                left.rename(known);
                right.rename(known);
            }
        }
    }

    fn written(&self, mappings: &Mappings) -> String {
        match self {
            Self::Anywhere(value) => value.written(Reads::Other),
            Self::Field(field, comparison, value) => {
                let value = value.compared(Reads::of(field, mappings));
                let field = escaped_name(field);
                match comparison {
                    Comparison::Equal => format!("{field}:{value}"),
                    Comparison::NotEqual => {
                        format!("( _exists_:{field} AND NOT {field}:{value} )")
                    }
                    Comparison::Less => format!("{field}:<{value}"),
                    Comparison::AtMost => format!("{field}:<={value}"),
                    Comparison::Greater => format!("{field}:>{value}"),
                    Comparison::AtLeast => format!("{field}:>={value}"),
                }
            }
            Self::OneOf(field, values) => {
                let reads = Reads::of(field, mappings);
                let values = values.iter();
                let values: Vec<String> = values.map(|value| value.compared(reads)).collect();
                format!("{}:( {} )", escaped_name(field), values.join(" OR "))
            }
            Self::Not(term) => format!("NOT({})", term.written(mappings)),
            Self::Both(left, right) => format!(
                "({} AND {})",
                left.written(mappings),
                right.written(mappings)
            ),
            Self::Either(left, right) => format!(
                "({} OR {})",
                left.written(mappings),
                right.written(mappings)
            ),
            Self::Group(term) => in_parentheses(&term.written(mappings)),
        }
    }
}

impl Value {
    /// The value for a field that `reads` it so: a number below 0 keeps its sign, where alone it would be a word that must
    /// not be there. OpenSearch answers an error for `n=-5`.
    fn compared(&self, reads: Reads) -> String {
        match self.text.strip_prefix('-') {
            Some(number) if self.is_number => format!("\\-{number}"),
            _ => self.written(reads),
        }
    }

    fn written(&self, reads: Reads) -> String {
        let text = &self.text;
        if self.is_number {
            return text.clone();
        }
        let has_space = text.contains(' ');
        let is_pattern = has_wildcard(text);
        match reads {
            Reads::Whole if is_pattern => escaped(text).replace(' ', "\\ "),
            Reads::Words if self.is_quoted && (has_space || !is_pattern) => quoted(text),
            Reads::Whole | Reads::Other if has_space || text.is_empty() => quoted(text),
            // Alone, these join words.
            Reads::Whole | Reads::Other if matches!(text.as_str(), "AND" | "OR" | "NOT") => {
                quoted(text)
            }
            Reads::Whole | Reads::Words | Reads::Other => escaped(text),
        }
    }
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", escaped(text))
}

fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if SPECIAL.contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn escaped_name(field: &str) -> String {
    field.replace(' ', "\\ ")
}

/// Whether `text` has a `*` or a `?` that no `\` is before.
fn has_wildcard(text: &str) -> bool {
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => _ = chars.next(),
            '*' | '?' => return true,
            _ => (),
        }
    }
    false
}

#[cfg(test)]
mod tests;
