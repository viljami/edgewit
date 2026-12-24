//! Marks what a query matched in the hits of one index, as `highlight` asks ([`super`]).

use std::{borrow::Cow, collections::HashMap};

use serde_json::{Map, Value, json};
use tantivy::DocId;

use super::{
    super::{aliased, metadata::Names, query::Query, request::SearchRequest},
    FieldOptions, Highlight, length,
    terms::{self, Matcher},
    values::{self, Values},
};
use crate::{
    catalog::{IndexMeta, glob_matches},
    error::IndexError,
    fields,
    mapping::{FieldType, Mappings, TextField},
};

/// What `highlight` marks in the hits of an index.
#[derive(Debug, Clone)]
pub struct Marker<'a> {
    highlight: &'a Highlight,
    mappings: &'a Mappings,
    matchers: Vec<Matcher>,
    /// The field aliases, and the fields they stand for.
    aliases: Vec<(String, &'a str)>,
    /// The longest value to split into words, and the index that says so.
    longest: Option<(usize, &'a str)>,
}

/// The markers of a search, one for each target with a hit, made once.
pub struct Markers<'a> {
    request: &'a SearchRequest,
    found: HashMap<usize, Marker<'a>>,
}

impl<'a> Markers<'a> {
    #[must_use]
    pub fn of(request: &'a SearchRequest) -> Self {
        Self {
            request,
            found: HashMap::new(),
        }
    }

    /// The marker of the target with the number `target`; `None` for a search without `highlight`.
    pub fn on(&mut self, target: usize, meta: &'a IndexMeta) -> Option<&Marker<'a>> {
        let (highlight, query) = (self.request.highlight.as_ref()?, &self.request.query);
        let new = || Marker::of(highlight, query, meta);
        Some(self.found.entry(target).or_insert_with(new))
    }
}

/// What a hit shows of its marked words, by field.
#[derive(Default)]
struct Shown {
    doc: DocId,
    fragments: Map<String, Value>,
    offsets: Map<String, Value>,
}

/// A token of a field, and where it stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token<'a> {
    pub text: Cow<'a, str>,
    pub position: usize,
    /// Which of the field's values it is in, and where.
    pub(super) value: usize,
    pub(super) start: usize,
    pub(super) end: usize,
}

impl<'a> Marker<'a> {
    #[must_use]
    pub fn new(highlight: &'a Highlight, query: &Query, mappings: &'a Mappings) -> Self {
        Self {
            highlight,
            mappings,
            matchers: terms::of(&aliased::query(query, mappings, None), mappings),
            aliases: mappings.aliases(),
            longest: None,
        }
    }

    /// What marks the words of `query` in the hits of an index, by its settings too.
    #[must_use]
    pub fn of(highlight: &'a Highlight, query: &Query, meta: &'a IndexMeta) -> Self {
        let names = Names::of(meta).to_mark();
        let query = aliased::query(query, &meta.mappings, Some(names));
        let longest = meta.settings.highlighted();
        Self {
            longest: longest.map(|longest| (longest, meta.name.as_str())),
            ..Self::new(highlight, &query, &meta.mappings)
        }
    }

    /// Adds to `hit` its `highlight`, each field with a marked word and its fragments, and for the fields that ask for
    /// `offsets` its `highlight_offsets`. `doc` is its number in its segment.
    ///
    /// # Errors
    ///
    /// OpenSearch's for a value longer than the index allows.
    pub fn mark(
        &self,
        (source, doc): (&Value, DocId),
        hit: &mut Map<String, Value>,
    ) -> Result<(), IndexError> {
        let mut out = Shown {
            doc,
            ..Shown::default()
        };
        for (path, values) in &values::of(source) {
            let Some(field) = fields::lookup(self.mappings, path) else {
                continue;
            };
            self.named(path, field, values, &mut out)?;
            // Its multi-fields have its values too.
            for (name, field) in fields::multi_fields(self.mappings, path)
                .into_iter()
                .flatten()
            {
                self.named(&format!("{path}.{name}"), field.main(), values, &mut out)?;
            }
        }
        for (name, fields) in [
            ("highlight", out.fragments),
            ("highlight_offsets", out.offsets),
        ] {
            if !fields.is_empty() {
                hit.insert(name.to_owned(), fields.into());
            }
        }
        Ok(())
    }

    /// The `values` of the `keyword` field at `path` that its index has, as it has them.
    fn known<'v>(&self, path: &str, values: &'v Values<'_>) -> Values<'v> {
        let normalizer = self.mappings.normalizer(path);
        let all = values.texts.iter().zip(&values.places);
        let (texts, places) = all
            .filter(|(text, _)| !self.mappings.ignores(path, text))
            .map(|(text, place)| match &normalizer {
                Some(normalizer) => (Cow::Owned(normalizer.normalize(text)), place),
                None => (Cow::Borrowed(text.as_ref()), place),
            })
            .unzip();
        Values { texts, places }
    }

    /// The `values` of [`Marker::known`], each one token: OpenSearch normalizes them once more to look for them.
    fn whole<'v>(&self, path: &str, values: &'v [Cow<'_, str>]) -> Vec<Token<'v>> {
        let normalizer = self.mappings.normalizer(path);
        let values = values.iter().enumerate();
        values
            .map(|(value, text)| Token {
                text: match &normalizer {
                    Some(normalizer) => Cow::Owned(normalizer.normalize(text)),
                    None => Cow::Borrowed(text),
                },
                position: value,
                value,
                start: 0,
                end: text.len(),
            })
            .collect()
    }

    /// Adds the fragments of the field at `path` to `out`, under its own name and those of its aliases.
    fn named(
        &self,
        path: &str,
        field: &FieldType,
        values: &Values<'_>,
        out: &mut Shown,
    ) -> Result<(), IndexError> {
        let aliases = self.aliases.iter().filter(|(_, target)| *target == path);
        for name in std::iter::once(path).chain(aliases.map(|(alias, _)| alias.as_str())) {
            self.field((name, path), field, values, out)?;
        }
        Ok(())
    }

    /// Adds the fragments of the field at `path` to `out` as `name`, if it has any.
    fn field(
        &self,
        (name, path): (&str, &str),
        field: &FieldType,
        values: &Values<'_>,
        out: &mut Shown,
    ) -> Result<(), IndexError> {
        let options = self
            .highlight
            .fields
            .iter()
            .find(|options| glob_matches(&options.pattern, name));
        let Some(options) = options.filter(|_| self.mappings.is_indexed(path)) else {
            return Ok(());
        };
        // OpenSearch highlights a field of this type only by its whole name.
        if options.pattern.contains('*') && self.mappings.typed_parts(path).is_some() {
            return Ok(());
        }
        let matchers: Vec<&Matcher> = self
            .matchers
            .iter()
            .filter(|matcher| !self.highlight.require_field_match || matcher.field == path)
            .collect();
        if matchers.is_empty() {
            return Ok(());
        }
        let last = if self.mappings.keeps_offsets(path) {
            length::check(self.longest, options, None)?;
            None
        } else {
            let read = length::Read {
                name,
                values: &values.texts,
                doc: out.doc,
            };
            length::check(self.longest, options, Some(&read))?;
            options.last_start
        };
        let sent = values;
        let known: Values<'_>;
        let values = if matches!(field, FieldType::Keyword) {
            known = self.known(path, values);
            &known
        } else {
            values
        };
        let (places, values) = (&values.places, &values.texts);
        let tokens = match field {
            FieldType::Text(field) => words(values, field),
            FieldType::Keyword => self.whole(path, values),
            _ => return Ok(()),
        };
        let mut marked = vec![false; tokens.len()];
        for matcher in matchers {
            matcher.mark(&tokens, &mut marked);
        }
        let mut spans = vec![Vec::new(); values.len()];
        let found = tokens
            .iter()
            .zip(marked)
            .filter(|(token, marked)| *marked && token.start < token.end)
            .filter(|(token, _)| last.is_none_or(|last| length::is_within(token, values, last)));
        let mut found: Vec<&Token<'_>> = found.map(|(token, _)| token).collect();
        found.sort_by_key(|token| (token.value, token.start, token.end));
        for token in found {
            let spans: &mut Vec<(usize, usize)> = &mut spans[token.value];
            match spans.last_mut() {
                // Tokens that overlap, such as the pairs of `cjk`, are one mark. As in Lucene, it ends with the last one,
                // also when that one is in another.
                Some(last) if token.start < last.1 => last.1 = token.end,
                _ => spans.push((token.start, token.end)),
            }
        }
        let hit = values
            .iter()
            .zip(&spans)
            .filter(|(_, spans)| !spans.is_empty());
        let fragments: Vec<Value> = if matches!(field, FieldType::Keyword) {
            let most = match options.number_of_fragments {
                0 => usize::MAX,
                most => most,
            };
            hit.take(most)
                .map(|(value, _)| self.tagged(value).into())
                .collect()
        } else {
            hit.flat_map(|(value, spans)| self.fragments(options, value, spans))
                .map(Value::String)
                .collect()
        };
        if !fragments.is_empty() {
            out.fragments.insert(name.to_owned(), fragments.into());
            if options.offsets {
                let found = values.iter().zip(places).zip(&spans);
                let found = found.flat_map(|((text, &place), spans)| match field {
                    FieldType::Keyword if !spans.is_empty() => {
                        let sent = sent.at(place);
                        offsets(place, sent, &[(0, sent.len())])
                    }
                    _ => offsets(place, text, spans),
                });
                out.offsets.insert(name.to_owned(), found.collect());
            }
        }
        Ok(())
    }

    fn escape(&self, piece: &str) -> String {
        if self.highlight.html {
            html(piece)
        } else {
            piece.to_owned()
        }
    }

    fn tagged(&self, piece: &str) -> String {
        let tag = |tags: &[String], default: &str| {
            tags.first()
                .map_or_else(|| default.to_owned(), Clone::clone)
        };
        let pre = tag(&self.highlight.pre_tags, "<em>");
        let post = tag(&self.highlight.post_tags, "</em>");
        format!("{pre}{}{post}", self.escape(piece))
    }

    /// The fragments of a `text` value with a word in them that `spans` marks.
    fn fragments(
        &self,
        options: &FieldOptions,
        text: &str,
        spans: &[(usize, usize)],
    ) -> Vec<String> {
        let render = |start: usize, end: usize| {
            let mut out = String::new();
            let mut at = start;
            for &(from, to) in spans
                .iter()
                .filter(|(from, to)| *from >= start && *to <= end)
            {
                out.push_str(&self.escape(&text[at..from]));
                out.push_str(&self.tagged(&text[from..to]));
                at = to;
            }
            out.push_str(&self.escape(&text[at..end]));
            out
        };
        let (size, most) = (options.fragment_size, options.number_of_fragments);
        if most == 0 || text.chars().count() <= size {
            return vec![render(0, text.len())];
        }
        chunks(text, size)
            .into_iter()
            .filter(|(start, end)| spans.iter().any(|(from, to)| from >= start && to <= end))
            .take(most)
            .map(|(start, end)| render(start, end))
            .collect()
    }
}

/// Where the `spans` of `text`, the field's value number `place`, stand: in UTF-16 units, as those of `_analyze`.
fn offsets(place: usize, text: &str, spans: &[(usize, usize)]) -> Vec<Value> {
    let (mut at, mut units) = (0, 0);
    let mut to = |end: usize| {
        units += text[at..end].encode_utf16().count();
        at = end;
        units
    };
    let places = spans.iter().map(|&(start, end)| {
        let (start, end) = (to(start), to(end));
        json!({"value": place, "start_offset": start, "end_offset": end})
    });
    places.collect()
}

/// The tokens of a `text` field, at the positions the index has them.
fn words<'a>(values: &[Cow<'a, str>], field: &TextField) -> Vec<Token<'a>> {
    let analyzed = field.index_analyzer().analyze_values(values);
    let tokens = analyzed.into_iter().enumerate();
    tokens
        .flat_map(|(value, tokens)| tokens.into_iter().map(move |token| (value, token)))
        .map(|(value, token)| Token {
            text: token.text.into(),
            position: usize::try_from(token.position).unwrap_or(usize::MAX),
            value,
            start: token.start,
            end: token.end,
        })
        .collect()
}

/// `text` cut between words into pieces of at most `size` characters (a longer word is a piece of its own).
fn chunks(text: &str, size: usize) -> Vec<(usize, usize)> {
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (start, end) in runs(text, |c| !c.is_whitespace()) {
        match out.last_mut() {
            Some(last) if text[last.0..end].chars().count() <= size => last.1 = end,
            _ => out.push((start, end)),
        }
    }
    out
}

/// The byte ranges of the longest runs of characters that pass `keep`.
fn runs(text: &str, keep: impl Fn(char) -> bool) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    for (at, c) in text.char_indices() {
        match (keep(c), start) {
            (true, None) => start = Some(at),
            (false, Some(from)) => {
                out.push((from, at));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(from) = start {
        out.push((from, text.len()));
    }
    out
}

fn html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}
