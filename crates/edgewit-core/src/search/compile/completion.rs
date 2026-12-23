//! Queries on a `completion` field (ADR 0166): those for whole texts, by their words on one line.

use tantivy::query::{BooleanQuery, EmptyQuery, Occur};

use super::{Compiled, Context, constant};
use crate::{
    analysis::Analyzer,
    completion::{forms, start},
    mapping::CompletionField,
    search::term_pattern,
};

/// The documents with a text whose words on one line are one of `lines`.
#[must_use]
pub fn lines(ctx: &Context<'_>, path: &str, lines: &[String], boost: f32) -> Compiled {
    if lines.is_empty() {
        return Box::new(EmptyQuery);
    }
    let lines = lines.iter().map(|line| {
        let query = term_pattern::starting(ctx, path, &start(line));
        (Occur::Should, query)
    });
    constant(Box::new(BooleanQuery::new(lines.collect())), boost)
}

/// The documents with a text of the same words as `text`, read with `analyzer` or the field's own.
#[must_use]
pub fn matching(
    ctx: &Context<'_>,
    (path, field): (&str, &CompletionField),
    (text, analyzer): (&str, Option<Analyzer>),
    boost: f32,
) -> Compiled {
    let found = match analyzer {
        // Any other than the field's own puts no words on a line: each is one text.
        Some(analyzer) => {
            let words = analyzer.analyze(text).into_iter();
            words.map(|word| word.text).collect()
        }
        None => forms(&field.search_analyzer(), field.reads(), text),
    };
    lines(ctx, path, &found, boost)
}
