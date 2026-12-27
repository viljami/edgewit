//! Which clauses an analyzer leaves no words of.

use std::cell::OnceCell;

use super::{ast::Node, expand::Expander};
use crate::{
    analysis::Analyzer,
    fields,
    mapping::{FieldType, Seeks},
    search::multi_match,
};

/// Tells whether a clause is gone, as [`super::ast::IsGone`] has it.
pub(super) struct Gone<'a> {
    expander: &'a Expander<'a>,
    /// The analyzers of the default fields, for words and for phrases.
    defaults: [OnceCell<Option<Vec<Analyzer>>>; 2],
}

impl<'a> Gone<'a> {
    pub fn new(expander: &'a Expander<'a>) -> Self {
        Self {
            expander,
            defaults: [OnceCell::new(), OnceCell::new()],
        }
    }

    pub fn is_gone(&self, field: Option<&str>, node: &Node) -> bool {
        match node {
            Node::Group { clauses, .. } => clauses.is_empty(),
            Node::Term {
                field: own, text, ..
            } => {
                let field = own.as_deref().or(field);
                !self.expander.is_comparison(field, text) && self.leaves_nothing(field, text, false)
            }
            Node::Words { words } => {
                let text = words.join(" ");
                !self.expander.is_comparison(field, &text)
                    && self.leaves_nothing(field, &text, false)
            }
            Node::Phrase {
                field: own, text, ..
            } => self.leaves_nothing(own.as_deref().or(field), text, true),
            _ => false,
        }
    }

    /// Whether it is so for one word of several.
    pub fn is_gone_word(&self, field: Option<&str>, word: &str) -> bool {
        self.leaves_nothing(field, word, false)
    }

    /// Whether every field has an analyzer, and none makes a token of `text`.
    fn leaves_nothing(&self, field: Option<&str>, text: &str, quoted: bool) -> bool {
        let of_field;
        let analyzers = if field.is_some() {
            of_field = self.analyzers(field, quoted);
            &of_field
        } else {
            self.defaults[usize::from(quoted)].get_or_init(|| self.analyzers(None, quoted))
        };
        analyzers.as_ref().is_some_and(|analyzers| {
            analyzers
                .iter()
                .all(|analyzer| analyzer.finds_nothing(text))
        })
    }

    /// The analyzers of the fields, each once; `None` when one of the fields has none, or none is mapped.
    fn analyzers(&self, field: Option<&str>, quoted: bool) -> Option<Vec<Analyzer>> {
        let query = self.expander.query;
        let named = if quoted {
            &query.quoted.analyzer
        } else {
            &None
        };
        let named = named.as_ref().or(query.analyzer.as_ref());
        let named = named.and_then(|name| self.expander.mappings.analyzers.analyzer(name));
        let seeks = if quoted || query.kind.is_phrase() {
            Seeks::Phrase
        } else {
            Seeks::Words
        };
        let mut analyzers = Vec::new();
        let fields = if quoted {
            multi_match::expand(self.expander.mappings, &self.expander.quoted(field))
        } else {
            self.expander.weighted(field, |_| true)
        };
        for (name, _) in fields {
            let Some(kind) = fields::lookup(self.expander.mappings, &name) else {
                continue;
            };
            // An analyzer that the query names is for any field.
            let analyzer = match (&named, kind) {
                (Some(named), _) => named.clone(),
                (None, FieldType::Text(text)) => text.analyzer_of(seeks),
                (None, _) => return None,
            };
            if !analyzers.contains(&analyzer) {
                analyzers.push(analyzer);
            }
        }
        (!analyzers.is_empty()).then_some(analyzers)
    }
}
