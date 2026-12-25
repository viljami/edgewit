//! The `term` suggester: for each word of a text, the words of the field that are spelled like it.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/did-you-mean/#term-suggester>

use super::{
    Choice, Entry,
    options::{Shape, is_value},
    spelling::Spelling,
    units,
    words::{Reading, Words},
};
use crate::{error::IndexError, json_tree::Field, search::compile::Context};

/// Parses the options of a `term` suggester.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for another option, and those of the options.
pub fn parse(params: &[Field]) -> Result<(Shape, Spelling), IndexError> {
    let (mut shape, mut spelling) = (Shape::default(), Spelling::default());
    for field in params {
        let (name, pos) = (&field.name, field.value.pos);
        if !is_value(&field.value) {
            let reason = format!("suggester[term] parsing failed on [{name}]");
            return Err(IndexError::parsing(reason, pos));
        }
        if !shape.read(field)? && !spelling.read(field)? {
            let reason = format!("suggester[term] doesn't support field [{name}]");
            return Err(IndexError::parsing(reason, pos));
        }
    }
    Ok((shape.whole(params)?, spelling))
}

/// The entries of each word of `text`, with at most `count` others.
///
/// # Errors
///
/// Any tantivy failure.
pub fn entries(
    ctx: &Context<'_>,
    path: &str,
    reading: &Reading<'_>,
    (text, count): (&str, usize),
    spelling: &Spelling,
) -> Result<Vec<Entry>, IndexError> {
    let words = Words::of(ctx, path)?;
    let entry = |token: crate::analysis::Token| {
        let near = match &words {
            Some(words) => spelling.near(words, &token.text, count, spelling.min_doc_freq)?,
            None => Vec::new(),
        };
        let choices = near.into_iter().map(|near| Choice {
            text: near.text,
            score: near.score,
            freq: Some(near.documents),
            highlighted: None,
        });
        Ok(Entry {
            text: token.text,
            offset: units(&text[..token.start]),
            length: units(&text[token.start..token.end]),
            cutoff: 0.0,
            choices: choices.collect(),
        })
    };
    reading.words(text)?.into_iter().map(entry).collect()
}
