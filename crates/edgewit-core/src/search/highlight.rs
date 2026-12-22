//! `highlight` on `_search`: marks the words a query matched in each hit's `_source` values.
//! Edgewit marks whole words of a `text` value, the way the default `unified` highlighter does for the standard
//! analyzer, with fragments cut at word boundaries rather than sentences, and a `keyword` value as a whole.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/highlight/>

use std::{borrow::Cow, collections::HashSet};

use serde_json::{Map, Value};

use crate::{
    catalog::glob_matches,
    error::IndexError,
    fields,
    json_tree::{Field, Kind, Node},
    mapping::{FieldType, Mappings, TextField},
};

pub mod terms;

use super::query::Query;
use terms::{Matcher, Matchers};

const DEFAULT_FRAGMENT_SIZE: usize = 100;
const DEFAULT_FRAGMENTS: usize = 5;

/// A parsed `highlight` object.
#[derive(Debug, Clone, PartialEq)]
pub struct Highlight {
    pub pre_tags: Vec<String>,
    pub post_tags: Vec<String>,
    /// Field patterns, each with its own fragment settings.
    pub fields: Vec<FieldOptions>,
    /// `require_field_match` (default `true`): only fields a query clause names are marked.
    pub require_field_match: bool,
    /// `encoder: html`: escape the value before marking it.
    pub html: bool,
}

/// One entry of `fields`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldOptions {
    pub pattern: String,
    pub fragment_size: usize,
    /// `0`: the whole value as one fragment.
    pub number_of_fragments: usize,
}

/// The settings a `highlight` object and each of its fields may carry and Edgewit applies or accepts.
const ACCEPTED: &[&str] = &[
    "type",
    "boundary_scanner",
    "boundary_chars",
    "boundary_max_scan",
    "fragmenter",
    "order",
    "tags_schema",
    "no_match_size",
    "phrase_limit",
    "max_analyzed_offset",
    "force_source",
    "fragment_offset",
];

/// Parses `highlight`.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown key or a value of the wrong kind, and
/// `parsing_exception` for `pre_tags` without `post_tags`.
pub fn parse(field: &Field) -> Result<Highlight, IndexError> {
    let Some(entries) = field.value.fields() else {
        return Err(wrong(field));
    };
    let mut highlight = Highlight {
        pre_tags: vec!["<em>".into()],
        post_tags: vec!["</em>".into()],
        fields: Vec::new(),
        require_field_match: true,
        html: false,
    };
    let mut defaults = FieldOptions {
        pattern: String::new(),
        fragment_size: DEFAULT_FRAGMENT_SIZE,
        number_of_fragments: DEFAULT_FRAGMENTS,
    };
    let mut fields = Vec::new();
    let (mut pre, mut post) = (false, false);
    for entry in entries {
        match entry.name.as_str() {
            "pre_tags" => {
                highlight.pre_tags = strings(entry)?;
                pre = true;
            }
            "post_tags" => {
                highlight.post_tags = strings(entry)?;
                post = true;
            }
            "require_field_match" => highlight.require_field_match = flag(entry)?,
            "encoder" => highlight.html = entry.value.to_value() == "html",
            "fields" => fields = field_entries(entry)?,
            "highlight_query" => {}
            _ => {
                if !fragment_option(entry, &mut defaults)? {
                    return Err(unknown("highlight", entry));
                }
            }
        }
    }
    for (pattern, settings) in fields {
        let mut options = FieldOptions {
            pattern: pattern.name.clone(),
            ..defaults.clone()
        };
        for entry in settings {
            if !options_or_tags(entry, &mut options)? {
                return Err(IndexError::x_content(
                    entry.value.pos,
                    "highlight",
                    "failed to parse field [fields]",
                    Some(unknown("highlight_field", entry)),
                ));
            }
        }
        highlight.fields.push(options);
    }
    if pre && !post {
        return Err(IndexError::parsing(
            "pre_tags are set but post_tags are not set",
            field.value.end,
        ));
    }
    Ok(highlight)
}

/// `fields` as an object of patterns, or an array of one-pattern objects.
fn field_entries(entry: &Field) -> Result<Vec<(&Field, &[Field])>, IndexError> {
    let objects: Vec<&Node> = match &entry.value.kind {
        Kind::Array(items) => items.iter().collect(),
        Kind::Object(_) => vec![&entry.value],
        _ => return Err(wrong(entry)),
    };
    let mut out = Vec::new();
    for object in objects {
        for pattern in object.fields().ok_or_else(|| wrong(entry))? {
            out.push((
                pattern,
                pattern.value.fields().ok_or_else(|| wrong(pattern))?,
            ));
        }
    }
    Ok(out)
}

/// A per-field setting; the tags and the field match apply to the whole request in Edgewit.
fn options_or_tags(entry: &Field, options: &mut FieldOptions) -> Result<bool, IndexError> {
    Ok(matches!(
        entry.name.as_str(),
        "pre_tags"
            | "post_tags"
            | "require_field_match"
            | "encoder"
            | "highlight_query"
            | "matched_fields"
    ) || fragment_option(entry, options)?)
}

/// Applies a fragment setting; `false` for a key that is not one.
fn fragment_option(entry: &Field, options: &mut FieldOptions) -> Result<bool, IndexError> {
    match entry.name.as_str() {
        "fragment_size" => options.fragment_size = count(entry)?,
        "number_of_fragments" => options.number_of_fragments = count(entry)?,
        name => return Ok(ACCEPTED.contains(&name)),
    }
    Ok(true)
}

/// The `highlight` object of a hit: each field whose value has a marked word, with its fragments.
#[must_use]
pub fn render(
    highlight: &Highlight,
    query: &Query,
    source: &Value,
    mappings: &Mappings,
) -> Option<Map<String, Value>> {
    let matchers = terms::of(query);
    let mut values = Vec::new();
    flatten("", source, &mut values);
    let mut out = Map::new();
    for (path, text) in values {
        let Some(field) = fields::lookup(mappings, &path) else {
            continue;
        };
        let mut fields = vec![(path.clone(), field)];
        // The fields in a `text` field have its values too.
        if let FieldType::Text(outer) = field {
            let inner = outer.fields.iter();
            fields.extend(inner.map(|(name, field)| (format!("{path}.{name}"), field)));
        }
        for (path, field) in fields {
            let options = highlight
                .fields
                .iter()
                .find(|options| glob_matches(&options.pattern, &path));
            let Some(options) = options.filter(|_| mappings.is_indexed(&path)) else {
                continue;
            };
            let on = Marking {
                highlight,
                options,
                matchers: &matchers,
                path: &path,
            };
            let entry = out.get(&path).and_then(Value::as_array);
            let fragments = match field {
                FieldType::Text(field) => on.words(&text, field),
                FieldType::Keyword if !mappings.ignores(&path, &text) => {
                    on.value(&text, entry.map_or(0, Vec::len))
                }
                _ => Vec::new(),
            };
            if fragments.is_empty() {
                continue;
            }
            let entry = out.entry(path).or_insert_with(|| Value::Array(Vec::new()));
            if let Value::Array(items) = entry {
                items.extend(fragments.into_iter().map(Value::String));
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

/// The strings, numbers and booleans of `value` by dotted path, arrays flattened.
fn flatten<'a>(prefix: &str, value: &'a Value, out: &mut Vec<(String, Cow<'a, str>)>) {
    match value {
        Value::Object(object) => {
            for (key, value) in object {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                flatten(&path, value, out);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| flatten(prefix, item, out)),
        Value::String(text) => out.push((prefix.to_owned(), text.into())),
        Value::Number(_) | Value::Bool(_) => {
            out.push((prefix.to_owned(), value.to_string().into()));
        }
        Value::Null => {}
    }
}

/// How one field of a hit is marked.
struct Marking<'a> {
    highlight: &'a Highlight,
    options: &'a FieldOptions,
    matchers: &'a Matchers,
    path: &'a str,
}

impl Marking<'_> {
    /// Those of `matchers` that count on the field.
    fn on<'m>(&self, matchers: &'m [Matcher]) -> Vec<&'m Matcher> {
        matchers
            .iter()
            .filter(|matcher| !self.highlight.require_field_match || matcher.on(self.path))
            .collect()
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

    /// A `keyword` value: marked whole when it matches, unless the field has its number of fragments, `shown`.
    fn value(&self, text: &str, shown: usize) -> Vec<String> {
        let most = self.options.number_of_fragments;
        let full = most > 0 && shown >= most;
        let matches = || {
            let matchers = self.on(&self.matchers.values);
            matchers.iter().any(|matcher| matcher.marks(text))
        };
        if full || !matches() {
            return Vec::new();
        }
        vec![self.tagged(text)]
    }

    /// The marked fragments of a `text` value; none when no word matched.
    fn words(&self, text: &str, field: &TextField) -> Vec<String> {
        let on = self.on(&self.matchers.words);
        let spans = if field.stems() {
            stemmed_spans(text, &on, field)
        } else {
            spans(text, &on)
        };
        if spans.is_empty() {
            return Vec::new();
        }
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
        let (size, most) = (self.options.fragment_size, self.options.number_of_fragments);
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

/// The byte ranges of the words some matcher marks.
fn spans(text: &str, on: &[&Matcher]) -> Vec<(usize, usize)> {
    runs(text, char::is_alphanumeric)
        .into_iter()
        .filter(|&(from, to)| {
            let word = text[from..to].to_lowercase();
            on.iter().any(|matcher| matcher.marks(&word))
        })
        .collect()
}

/// The byte ranges of the words whose token some matcher marks, in a field whose analyzer stems: `runs` marks `Running`.
fn stemmed_spans(text: &str, on: &[&Matcher], field: &TextField) -> Vec<(usize, usize)> {
    let wanted: HashSet<String> = on
        .iter()
        .filter_map(|matcher| matcher.text())
        .flat_map(|query| field.search_analyzer().analyze(query))
        .map(|token| token.text)
        .collect();
    field
        .index_analyzer()
        .analyze(text)
        .into_iter()
        .filter(|token| {
            wanted.contains(&token.text)
                || on
                    .iter()
                    .any(|matcher| matcher.text().is_none() && matcher.marks(&token.text))
        })
        .map(|token| (token.start, token.end))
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

/// A string or an array of them; numbers and booleans count as their text, as OpenSearch reads them.
fn strings(entry: &Field) -> Result<Vec<String>, IndexError> {
    let text = |value: Value| match value {
        Value::String(text) => Ok(text),
        Value::Number(_) | Value::Bool(_) => Ok(value.to_string()),
        _ => Err(wrong(entry)),
    };
    match entry.value.to_value() {
        Value::Array(items) => items.into_iter().map(text).collect(),
        value => text(value).map(|one| vec![one]),
    }
}

fn flag(entry: &Field) -> Result<bool, IndexError> {
    match &entry.value.kind {
        Kind::Bool(value) => Ok(*value),
        _ => Err(wrong(entry)),
    }
}

/// A whole number, or a string holding one.
fn count(entry: &Field) -> Result<usize, IndexError> {
    let parsed = match &entry.value.kind {
        Kind::Number(number) => number
            .as_u64()
            .and_then(|number| usize::try_from(number).ok()),
        Kind::String(text) => text.parse().ok(),
        _ => None,
    };
    parsed.ok_or_else(|| wrong(entry))
}

fn unknown(parser: &str, entry: &Field) -> IndexError {
    IndexError::x_content(
        entry.pos,
        parser,
        &format!("unknown field [{}]", entry.name),
        None,
    )
}

fn wrong(entry: &Field) -> IndexError {
    IndexError::x_content(
        entry.value.pos,
        "highlight",
        &format!("failed to parse field [{}]", entry.name),
        None,
    )
}

#[cfg(test)]
mod tests;
