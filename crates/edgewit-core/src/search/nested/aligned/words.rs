//! Which keywords a pattern or a `fuzzy` query looks for, each found once in the texts of a segment (ADR 0279).

use std::sync::Arc;

use super::plain::is_keyword;
use crate::{
    fields,
    mapping::FieldType,
    search::{
        column::{Columns, Ords, Test},
        compile::Context,
        fuzzy,
        query::Query,
        term_pattern::{self, Matcher},
    },
};

pub enum Words {
    Like(Matcher),
    These(Vec<String>),
}

/// The `keyword` field that `query` looks into, and what for. `None` for another query, and for one with an error.
pub fn of<'a>(ctx: &Context<'_>, query: &'a Query) -> Option<(&'a str, Words)> {
    let path = match query {
        Query::TermPattern(query) => &query.field,
        Query::Fuzzy(query) => match query.fields.as_slice() {
            [(field, _)] => field,
            _ => return None,
        },
        _ => return None,
    };
    if !is_keyword(ctx.mappings, path) {
        return None;
    }
    let words = match query {
        Query::TermPattern(query) => Words::Like(term_pattern::matcher(ctx, query)?),
        Query::Fuzzy(query) => Words::These(fuzzy::words(ctx, query).ok()?),
        _ => return None,
    };
    Some((path, words))
}

/// The most words of a text that a pattern is taken for.
const MOST: usize = 1024;

/// The `text` field that `query`, a pattern, looks into, and the words it finds there. `None` for another query, for one
/// with an error, and for one that finds very many.
pub fn of_text<'a>(ctx: &Context<'_>, query: &'a Query) -> Option<(&'a str, Vec<String>)> {
    let is_text = |path: &str| {
        let field = fields::lookup(ctx.mappings, path);
        matches!(field, Some(FieldType::Text(_)))
    };
    let (path, words) = match query {
        Query::TermPattern(query) if is_text(&query.field) => {
            (&query.field, term_pattern::words(ctx, query, MOST)?)
        }
        Query::Fuzzy(query) => match query.fields.as_slice() {
            [(field, _)] if is_text(field) => (field, fuzzy::words(ctx, query).ok()?),
            _ => return None,
        },
        _ => return None,
    };
    Some((path, words))
}

impl Words {
    /// The test of a keyword in the segment of `columns`.
    ///
    /// # Errors
    ///
    /// Any failure to read its texts.
    pub fn in_segment(&self, columns: &Columns) -> tantivy::Result<Test> {
        let mut ords = Ords::default();
        if let Some(column) = &columns.text {
            match self {
                Self::Like(matcher) => matcher.each(column, |_, ord| ords.insert(ord))?,
                Self::These(words) => {
                    for word in words {
                        if let Some(ord) = column.dictionary().term_ord(word)? {
                            ords.insert(ord);
                        }
                    }
                }
            }
        }
        Ok(Test::Ords(Arc::new(ords)))
    }
}
