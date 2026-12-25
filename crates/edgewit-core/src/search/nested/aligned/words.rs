//! Which keywords a pattern or a `fuzzy` query looks for, each found once in the texts of a segment (ADR 0279).

use std::sync::Arc;

use super::plain::is_keyword;
use crate::search::{
    column::{Columns, Ords, Test},
    compile::Context,
    fuzzy,
    query::Query,
    term_pattern::{self, Matcher},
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
