//! What a rule asks of a document.

use std::collections::BTreeSet;

use crate::{document::Document, value::Test};

#[derive(Debug, Clone)]
pub enum Expr {
    All(Vec<Self>),
    Any(Vec<Self>),
    Not(Box<Self>),
    Is(Is),
}

/// That a value is like a [`Test`].
#[derive(Debug, Clone)]
pub struct Is {
    /// Any field without it.
    pub field: Option<Field>,
    pub test: Test,
}

/// A field, which the logs may call as the rule does or as the Elastic Common Schema does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub written: String,
    /// Its name in the schema, when that is another.
    pub common: Option<String>,
}

impl Field {
    /// The name that OpenSearch gives it.
    #[must_use]
    pub fn name(&self) -> &str {
        self.common.as_ref().unwrap_or(&self.written)
    }
}

impl Expr {
    /// One of `parts`, or the only one of them.
    #[must_use]
    pub fn any(mut parts: Vec<Self>) -> Self {
        match parts.pop() {
            Some(only) if parts.is_empty() => only,
            Some(last) => {
                parts.push(last);
                Self::Any(parts)
            }
            None => Self::Any(parts),
        }
    }

    /// Whether `document` is what is asked for. As in OpenSearch, that a field is not something also asks for the field.
    #[must_use]
    pub fn matches(&self, document: Document<'_>) -> bool {
        self.holds(document, true)
    }

    /// Whether it is as `wanted`: true or false.
    fn holds(&self, document: Document<'_>, wanted: bool) -> bool {
        match (self, wanted) {
            (Self::All(parts), true) | (Self::Any(parts), false) => {
                parts.iter().all(|part| part.holds(document, wanted))
            }
            (Self::Any(parts), true) | (Self::All(parts), false) => {
                parts.iter().any(|part| part.holds(document, wanted))
            }
            (Self::Not(part), _) => part.holds(document, !wanted),
            (Self::Is(is), _) => is.holds(document, wanted),
        }
    }

    /// As a query string, as OpenSearch shows it.
    #[must_use]
    pub fn query(&self) -> String {
        self.written(true)
    }

    fn written(&self, wanted: bool) -> String {
        let joined = |parts: &[Self], word: &str| {
            let parts = parts.iter();
            let parts: Vec<String> = parts
                .map(|part| format!("({})", part.written(wanted)))
                .collect();
            parts.join(word)
        };
        match (self, wanted) {
            (Self::All(parts), true) | (Self::Any(parts), false) => joined(parts, " AND "),
            (Self::Any(parts), true) | (Self::All(parts), false) => joined(parts, " OR "),
            (Self::Not(part), _) => match part.as_ref() {
                Self::Is(_) => format!("({})", part.written(!wanted)),
                _ => format!("(({}))", part.written(!wanted)),
            },
            (Self::Is(is), _) => is.written(wanted),
        }
    }

    /// The names of the fields that it asks for.
    #[must_use]
    pub fn fields(&self) -> BTreeSet<&str> {
        match self {
            Self::All(parts) | Self::Any(parts) => parts.iter().flat_map(Self::fields).collect(),
            Self::Not(part) => part.fields(),
            Self::Is(is) => is.field.iter().map(Field::name).collect(),
        }
    }
}

impl Is {
    fn holds(&self, document: Document<'_>, wanted: bool) -> bool {
        let values = match &self.field {
            Some(field) => {
                let mut values = document.values(&field.written);
                values.extend(field.common.iter().flat_map(|name| document.values(name)));
                values
            }
            None => document.all(),
        };
        if matches!(self.test, Test::Missing) {
            return values.is_empty() == wanted;
        }
        let is_there = !values.is_empty() || self.field.is_none();
        let is_it = values.into_iter().any(|value| self.test.matches(value));
        is_it == wanted && is_there
    }

    fn written(&self, wanted: bool) -> String {
        let not = if wanted { "" } else { "NOT " };
        match &self.field {
            None => format!("{not}{}", self.keyword()),
            Some(field) if wanted => format!("{}: {}", field.name(), self.test),
            Some(field) => format!("{not}{0}: {1} AND _exists_: {0}", field.name(), self.test),
        }
    }

    /// A value of any field: a number is written as a text.
    fn keyword(&self) -> String {
        match &self.test {
            Test::Number(number) => format!("\"{number}\""),
            test => test.to_string(),
        }
    }
}
