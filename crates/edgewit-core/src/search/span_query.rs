//! The `span_*` queries: words and phrases by where they are, as Lucene's span queries find and score them (ADR 0246). A
//! request gives a tree of rules, which becomes one of [`Part`](super::spans::Part)s on each shard.

use serde_json::Value;

use super::{
    fuzzy::Fuzzy,
    query::{Query, Range},
    refused::Refused,
    term_pattern::TermPattern,
};
pub mod compile;
mod parse;
pub mod shown;
mod words;

pub use parse::parse;

/// Documents with the spans of a rule.
#[derive(Debug, Clone, PartialEq)]
pub struct SpanQuery {
    pub rule: Rule,
    pub boost: f32,
}

/// Where to look.
#[derive(Debug, Clone, PartialEq)]
pub enum Rule {
    /// `span_term`.
    Term { field: String, value: Value },
    /// `span_multi`: one of the words that a query stands for.
    Like(Like),
    /// `span_near`: these, with at most `slop` words between them.
    Near {
        clauses: Vec<Rule>,
        slop: i32,
        in_order: bool,
    },
    /// `span_gap`, a clause of `span_near`: so many words, whatever they are.
    Gap { field: String, width: i32 },
    /// `span_or`.
    Or(Vec<Rule>),
    /// `span_not`: the first where the second is not, nor within `pre` words before it and `post` after.
    Not {
        rules: Box<[Rule; 2]>,
        pre: i32,
        post: i32,
    },
    /// `span_first`: one that is over after `end` words.
    First { rule: Box<Rule>, end: i32 },
    /// `span_containing`: the first around the second.
    Containing(Box<[Rule; 2]>),
    /// `span_within`: the second within the first.
    Within(Box<[Rule; 2]>),
    /// `field_masking_span`: a rule on one field that goes by the name of another.
    Mask { rule: Box<Rule>, field: String },
}

/// The query of a `span_multi`.
#[derive(Debug, Clone, PartialEq)]
pub enum Like {
    Pattern(TermPattern),
    Fuzzy(Fuzzy),
    Range(Range),
    /// One whose `rewrite` is no method.
    Refused(Refused),
}

impl Like {
    fn of(query: Query) -> Option<Self> {
        match query {
            Query::TermPattern(query) if !query.is_term() => Some(Self::Pattern(query)),
            Query::Fuzzy(query) => Some(Self::Fuzzy(query)),
            Query::Range(query) => Some(Self::Range(query)),
            Query::Refused(query) => Some(Self::Refused(query)),
            _ => None,
        }
    }

    /// The query by itself.
    #[must_use]
    pub fn query(&self) -> Query {
        match self {
            Self::Pattern(query) => Query::TermPattern(query.clone()),
            Self::Fuzzy(query) => Query::Fuzzy(query.clone()),
            Self::Range(query) => Query::Range(query.clone()),
            Self::Refused(query) => Query::Refused(query.clone()),
        }
    }

    /// The field that it looks in.
    #[must_use]
    pub fn field(&self) -> &str {
        match self {
            Self::Pattern(query) => &query.field,
            Self::Fuzzy(query) => query.fields.first().map_or("", |(field, _)| field),
            Self::Range(query) => &query.field,
            Self::Refused(query) => query.field.as_deref().unwrap_or_default(),
        }
    }

    fn field_mut(&mut self) -> Option<&mut String> {
        match self {
            Self::Pattern(query) => Some(&mut query.field),
            Self::Fuzzy(query) => query.fields.first_mut().map(|(field, _)| field),
            Self::Range(query) => Some(&mut query.field),
            Self::Refused(query) => query.field.as_mut(),
        }
    }
}

impl Rule {
    /// The rules that it is made of.
    pub(in crate::search) fn inner(&self) -> &[Self] {
        match self {
            Self::Term { .. } | Self::Like(_) | Self::Gap { .. } => &[],
            Self::Near { clauses, .. } | Self::Or(clauses) => clauses,
            Self::Not { rules, .. } | Self::Containing(rules) | Self::Within(rules) => &rules[..],
            Self::First { rule, .. } | Self::Mask { rule, .. } => std::slice::from_ref(rule),
        }
    }

    /// Calls `with` with each name of a field in it.
    pub fn each_field(&mut self, with: &mut dyn FnMut(&mut String)) {
        match self {
            Self::Term { field, .. } | Self::Gap { field, .. } => with(field),
            Self::Like(like) => {
                if let Some(field) = like.field_mut() {
                    with(field);
                }
            }
            Self::Near { clauses, .. } | Self::Or(clauses) => {
                for rule in clauses {
                    rule.each_field(with);
                }
            }
            Self::Not { rules, .. } | Self::Containing(rules) | Self::Within(rules) => {
                for rule in rules.iter_mut() {
                    rule.each_field(with);
                }
            }
            Self::First { rule, .. } => rule.each_field(with),
            Self::Mask { rule, field } => {
                rule.each_field(with);
                with(field);
            }
        }
    }

    /// The fields whose words it reads.
    #[must_use]
    pub fn fields(&self) -> Vec<&str> {
        match self {
            Self::Term { field, .. } => vec![field],
            Self::Like(like) => vec![like.field()],
            rule => rule.inner().iter().flat_map(Self::fields).collect(),
        }
    }

    /// The field that its spans go by.
    #[must_use]
    pub fn field(&self) -> &str {
        match self {
            Self::Term { field, .. } | Self::Gap { field, .. } | Self::Mask { field, .. } => field,
            Self::Like(like) => like.field(),
            // The big one, the one to leave some out of, or the first.
            rule => rule.inner().first().map_or("", Self::field),
        }
    }

    /// How many clauses Lucene counts in it.
    #[must_use]
    pub fn leaves(&self) -> usize {
        match self.inner() {
            [] => 1,
            rules => rules.iter().map(Self::leaves).sum(),
        }
    }
}

#[cfg(test)]
mod tests;
