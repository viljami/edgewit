//! The words of one document (`_termvectors`, ADR 0227): each field's words, where they stand, how common they are, and
//! the best of them. The document is one of the index, or one that is only in the request.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/termvector/>

use std::{collections::BTreeMap, sync::Arc};

use serde_json::{Map, Value, json};

use crate::{
    catalog::{IndexMeta, glob_matches},
    document::{self, Rules},
    error::IndexError,
    fields::{self, Indexed},
    mapping::{FieldType, Mappings},
    search::{compile::Context, now, sort::score_value, suggest::words::Words},
    shard::Shard,
};

pub mod request;

mod best;
mod split;
pub(crate) mod values;

pub use request::{Asked, Request};

use split::{Place, Split, times};

/// The id under which OpenSearch reads a document that is only in the request.
pub const ONLY_ASKED: &str = "_id_for_tv_api";

/// What is shown of the place of each word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Kept {
    positions: bool,
    offsets: bool,
    payloads: bool,
}

impl Kept {
    /// Of a field that is split again, whose payloads OpenSearch leaves out.
    const AGAIN: Self = Self {
        positions: true,
        offsets: true,
        payloads: false,
    };

    /// What a field keeps with `term_vector: {given}`.
    fn of(given: &str) -> Self {
        Self {
            positions: given.contains("positions"),
            offsets: given.contains("offsets"),
            payloads: given.contains("payloads"),
        }
    }
}

/// The words of one field, in their order, with their places.
struct Field {
    words: BTreeMap<String, Vec<Place>>,
    kept: Kept,
}

type Fields = BTreeMap<String, Field>;

/// The `term_vectors` of the document `id` of `shard` with this `source`, as `asked`.
///
/// # Errors
///
/// `mapper_parsing_exception` for a document of the request that the index would refuse, and any tantivy failure.
pub fn of(
    (meta, shard): (&IndexMeta, &Arc<Shard>),
    asked: &Asked,
    (id, source): (&str, &str),
) -> Result<Value, IndexError> {
    let mappings = &meta.mappings;
    let chosen = chosen(mappings, asked);
    let mut found = match &asked.document {
        Some(document) => {
            document::check(&Rules::of(meta), ONLY_ASKED, document)?;
            only_asked(mappings, asked, chosen.as_deref(), source)?
        }
        None => stored(mappings, asked, chosen.as_deref(), (id, source))?,
    };
    // One that the document lacks has no words.
    found.retain(|_, field| !field.words.is_empty());
    let searcher = shard.searcher();
    let ctx = Context::of((meta, shard), &searcher, now());
    let mut shown = Map::new();
    for (path, field) in found {
        let value = field_shown(&ctx, asked, (&path, field))?;
        shown.insert(path, value);
    }
    Ok(Value::Object(shown))
}

/// How often each word is in each field of the document in `asked`, which is only in the request, on an index with `mappings`.
///
/// # Errors
///
/// `mapper_parsing_exception` for a document that the index would refuse.
pub fn words(
    rules: &Rules<'_>,
    mappings: &Mappings,
    asked: &Asked,
) -> Result<BTreeMap<String, BTreeMap<String, u64>>, IndexError> {
    let Some(document) = &asked.document else {
        return Ok(BTreeMap::new());
    };
    document::check(rules, ONLY_ASKED, document)?;
    let source = Value::Object(document.clone()).to_string();
    let found = only_asked(mappings, asked, chosen(mappings, asked).as_deref(), &source)?;
    let counted = |field: Field| {
        let words = field.words.into_iter();
        words.map(|(word, places)| (word, times(&places))).collect()
    };
    Ok(found
        .into_iter()
        .map(|(path, field)| (path, counted(field)))
        .collect())
}

/// The fields that `asked` names, if it names any.
fn chosen(mappings: &Mappings, asked: &Asked) -> Option<Vec<String>> {
    asked.fields.as_ref().map(|patterns| {
        let mut leaves = fields::leaves(mappings);
        leaves.retain(|path| patterns.iter().any(|pattern| glob_matches(pattern, path)));
        leaves
    })
}

/// The fields of a document of the index: those that keep their words, and those that `chosen` or another analyzer asks
/// for, which are split again.
fn stored(
    mappings: &Mappings,
    asked: &Asked,
    chosen: Option<&[String]>,
    (id, source): (&str, &str),
) -> Result<Fields, IndexError> {
    let is_chosen = |path: &String| chosen.is_none_or(|chosen| chosen.contains(path));
    let mut found = Fields::new();
    let mut again = Vec::new();
    for (path, (texts, split)) in in_index(mappings, id, source) {
        let Some(kept) = mappings.term_vector(&path).filter(|_| is_chosen(&path)) else {
            continue;
        };
        let field = Field {
            words: split.words(&texts),
            kept: Kept::of(kept),
        };
        if chosen.is_none() && asked.analyzers.contains_key(&path) {
            again.push(path.clone());
        }
        found.insert(path, field);
    }
    again.extend(chosen.into_iter().flatten().cloned());
    again.retain(|path| {
        is_text(mappings, path)
            && (mappings.term_vector(path).is_none() || asked.analyzers.contains_key(path))
    });
    if again.is_empty() {
        return Ok(found);
    }
    let source = serde_json::from_str(source).unwrap_or_default();
    for path in again {
        let texts = values::at(&source, &path);
        if !texts.is_empty() {
            let split = Split::of(mappings, &path, asked.analyzers.get(&path));
            split.check(&texts)?;
            let field = Field {
                words: split.words_again(&texts),
                kept: Kept::AGAIN,
            };
            found.insert(path, field);
        }
    }
    Ok(found)
}

/// The fields of a document that is only in the request.
fn only_asked(
    mappings: &Mappings,
    asked: &Asked,
    chosen: Option<&[String]>,
    source: &str,
) -> Result<Fields, IndexError> {
    in_index(mappings, ONLY_ASKED, source)
        .into_iter()
        .filter(|(path, _)| chosen.is_none_or(|chosen| chosen.contains(path)))
        .map(|(path, (texts, split))| {
            let split = match asked.analyzers.get(&path) {
                Some(name) => Split::of(mappings, &path, Some(name)),
                None => split,
            };
            split.check(&texts)?;
            let field = Field {
                words: split.words_again(&texts),
                kept: Kept::AGAIN,
            };
            Ok((path, field))
        })
        .collect()
}

/// The texts that the index has of `source` in each field, and how it splits them.
fn in_index<'a>(
    mappings: &'a Mappings,
    id: &str,
    source: &str,
) -> BTreeMap<String, (Vec<String>, Split<'a>)> {
    let mut found: BTreeMap<String, (Vec<String>, Split<'a>)> = BTreeMap::new();
    for (path, value) in fields::indexed(mappings, id, source) {
        let (text, split) = match value {
            Indexed::Text(text, analyzer) => (text, Split::Analyzed(analyzer)),
            // It is normalized already.
            Indexed::Keyword(text) => (text, Split::Whole(None)),
            _ => continue,
        };
        // An object of a `nested` field is a document of its own.
        let is_inside = path
            .match_indices('.')
            .any(|(dot, _)| mappings.is_nested(&path[..dot]));
        if is_text(mappings, &path) && !is_inside {
            let entry = found.entry(path).or_insert_with(|| (Vec::new(), split));
            entry.0.push(text);
        }
    }
    found
}

/// Whether the field at `path` has words: an indexed `text` or `keyword`, by its own name.
fn is_text(mappings: &Mappings, path: &str) -> bool {
    matches!(
        fields::lookup_in(&mappings.properties, path),
        Some(FieldType::Text(_) | FieldType::Keyword)
    ) && mappings.is_indexed(path)
        && !mappings.is_wildcard(path)
        && !mappings.is_version(path)
}

/// `field` as the answer has it.
fn field_shown(
    ctx: &Context<'_>,
    asked: &Asked,
    (path, field): (&str, Field),
) -> Result<Value, IndexError> {
    let index = Words::of(ctx, path)?;
    // The index has each word of a document once.
    let once = ctx.mappings.keeps_words_once(path)
        || fields::is_match_only(ctx.mappings, path)
        || matches!(fields::lookup(ctx.mappings, path), Some(FieldType::Keyword));
    let with_word = |word: &str| {
        index
            .as_ref()
            .map_or(Ok(0), |index| index.documents_with(word))
    };
    let mut shown = Map::new();
    if asked.counts.of_fields {
        let occurrences = index.as_ref().map_or(Ok(0), Words::occurrences)?;
        shown.insert(
            "field_statistics".to_owned(),
            json!({
                "sum_doc_freq": occurrences,
                "doc_count": index.as_ref().map_or(0, |index| index.documents_with_any),
                "sum_ttf": match &index {
                    Some(index) if !once => index.total,
                    _ => occurrences,
                },
            }),
        );
    }
    let scores = match &asked.filter {
        Some(filter) => Some(filter.best(
            &field.words,
            index.as_ref().map(|index| index.documents_with_any),
            with_word,
        )?),
        None => None,
    };
    let mut terms = Map::new();
    for (word, places) in field.words {
        let score = match &scores {
            Some(scores) => match scores.get(&word) {
                Some(score) => Some(*score),
                None => continue,
            },
            None => None,
        };
        let mut term = Map::new();
        if asked.counts.of_words {
            let documents = with_word(&word)?;
            let times = match &index {
                Some(index) if !once => index.count(&word)?,
                _ => documents,
            };
            term.insert("doc_freq".to_owned(), documents.into());
            term.insert("ttf".to_owned(), times.into());
        }
        term.insert("term_freq".to_owned(), times(&places).into());
        let kept = Kept {
            positions: asked.places.positions && field.kept.positions,
            offsets: asked.places.offsets && field.kept.offsets,
            payloads: asked.places.payloads && field.kept.payloads,
        };
        if kept.positions || kept.offsets || kept.payloads {
            let tokens = places.iter().map(|place| place.shown(kept));
            term.insert("tokens".to_owned(), tokens.collect());
        }
        if let Some(score) = score {
            term.insert("score".to_owned(), score_value(score));
        }
        terms.insert(word, Value::Object(term));
    }
    shown.insert("terms".to_owned(), Value::Object(terms));
    Ok(Value::Object(shown))
}

#[cfg(test)]
mod tests;
