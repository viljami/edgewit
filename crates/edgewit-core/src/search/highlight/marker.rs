//! Marks what a query matched in the hits of one index, as `highlight` asks ([`super`]).

use std::{borrow::Cow, collections::HashMap};

use serde_json::{Map, Value};
use tantivy::DocId;

use super::{
    super::{aliased, derived, metadata::Names, query::Query, request::SearchRequest},
    FieldOptions, Fragmenter, Highlight, Highlighter, Scanner,
    found::Sought,
    length,
    passages::Word,
    plain,
    shown::{self, Texts},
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
    mappings: Cow<'a, Mappings>,
    matchers: Vec<Matcher>,
    /// What the `highlight_query` of each of the fields looks for, for those with one.
    own: Vec<Option<Vec<Matcher>>>,
    /// The field aliases, and the fields they stand for.
    aliases: Vec<(String, String)>,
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
    id: String,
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
        Self::by(highlight, query, (mappings, None))
    }

    fn by(
        highlight: &'a Highlight,
        query: &Query,
        (mappings, names): (&'a Mappings, Option<Names<'_>>),
    ) -> Self {
        let mappings = derived::shown::to_mark(highlight, mappings);
        let sought = |query: &Query| terms::of(&aliased::query(query, &mappings, names), &mappings);
        let own = highlight
            .fields
            .iter()
            .map(|options| options.query.as_deref().map(sought));
        let own = own.collect();
        let aliases = mappings.aliases().into_iter();
        let aliases = aliases.map(|(name, target)| (name, target.to_owned()));
        Self {
            highlight,
            matchers: sought(query),
            own,
            aliases: aliases.collect(),
            mappings,
            longest: None,
        }
    }

    /// What marks the words of `query` in the hits of an index, by its settings too.
    #[must_use]
    pub fn of(highlight: &'a Highlight, query: &Query, meta: &'a IndexMeta) -> Self {
        let names = Names::of(meta).to_mark();
        let longest = meta.settings.highlighted();
        Self {
            longest: longest.map(|longest| (longest, meta.name.as_str())),
            ..Self::by(highlight, query, (&meta.mappings, Some(names)))
        }
    }

    /// Adds to `hit` its `highlight`, each field with a marked word and its fragments, and for the fields that ask for
    /// `offsets` its `highlight_offsets`. `doc` is its number in its segment.
    ///
    /// # Errors
    ///
    /// OpenSearch's for a value longer than the index allows, and for a highlighter that is not there or cannot be used
    /// for a field.
    pub fn mark(
        &self,
        (source, doc): (&Value, DocId),
        hit: &mut Map<String, Value>,
    ) -> Result<(), IndexError> {
        let id = hit.get("_id").and_then(Value::as_str);
        let mut out = Shown {
            doc,
            id: id.unwrap_or_default().to_owned(),
            ..Shown::default()
        };
        for options in &self.highlight.fields {
            self.check(options)?;
        }
        for (path, values) in &values::of(source) {
            let Some(field) = fields::lookup(&self.mappings, path) else {
                continue;
            };
            self.named(path, field, values, &mut out)?;
            // Its multi-fields have its values too.
            for (name, field) in fields::multi_fields(&self.mappings, path)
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
        values
            .iter()
            .enumerate()
            .map(|(value, text)| self.token(path, (value, text)))
            .collect()
    }

    /// The tokens of one value of the `field` at `path`, as if it had no other.
    fn alone<'v>(&self, path: &str, field: &FieldType, value: &'v str) -> Vec<Token<'v>> {
        match field {
            FieldType::Text(field) => split(&[Cow::Borrowed(value)], field),
            _ => vec![self.token(path, (0, value))],
        }
    }

    /// The one token of the value `text`, with its number, of the `keyword` field at `path`.
    fn token<'v>(&self, path: &str, (value, text): (usize, &'v str)) -> Token<'v> {
        Token {
            text: match self.mappings.normalizer(path) {
                Some(normalizer) => Cow::Owned(normalizer.normalize(text)),
                None => Cow::Borrowed(text),
            },
            position: value,
            value,
            start: 0,
            end: text.len(),
        }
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

    /// Refuses `options` that no field, or not the one they name, can be highlighted with.
    fn check(&self, options: &FieldOptions) -> Result<(), IndexError> {
        let name = &options.pattern;
        if let Highlighter::Unknown(unknown) = &options.highlighter {
            return Err(IndexError::illegal_argument(format!(
                "unknown highlighter type [{unknown}] for the field [{name}]"
            )));
        }
        let path = self.mappings.target(name);
        match fields::lookup(&self.mappings, &path) {
            Some(field) if !name.contains('*') => self.check_field((name, &path), field, options),
            _ => Ok(()),
        }
    }

    /// Refuses `options` that the field at `path` cannot be highlighted with.
    fn check_field(
        &self,
        (name, path): (&str, &str),
        field: &FieldType,
        options: &FieldOptions,
    ) -> Result<(), IndexError> {
        let is_text = matches!(field, FieldType::Text(_));
        match options.highlighter {
            Highlighter::Unified
                if is_text
                    && options.number_of_fragments != 0
                    && options.scanner == Scanner::Chars =>
            {
                Err(IndexError::illegal_argument(
                    "Invalid boundary scanner type: chars",
                ))
            }
            Highlighter::Vectors if !self.has_places(path) => {
                Err(IndexError::illegal_argument(format!(
                    "the field [{name}] should be indexed with term vector with position offsets to be used with fast \
                     vector highlighter"
                )))
            }
            Highlighter::Plain if options.number_of_fragments != 0 => match &options.fragmenter {
                Fragmenter::Unknown(unknown) => Err(IndexError::illegal_argument(format!(
                    "unknown fragmenter option [{unknown}] for the field [{name}]"
                ))),
                _ => Ok(()),
            },
            _ => Ok(()),
        }
    }

    /// Whether `fvh` can highlight the field at `path`.
    fn has_places(&self, path: &str) -> bool {
        let kept = self.mappings.term_vector(path);
        kept.is_some_and(|kept| kept.starts_with("with_positions_offsets"))
    }

    /// The settings for the field at `path` with the name `name`, and their number.
    fn options(&self, name: &str, path: &str, field: &FieldType) -> Option<(usize, &FieldOptions)> {
        let mut all = self.highlight.fields.iter().enumerate();
        // The last ones win.
        all.rfind(|(_, options)| {
            let is_all = options.pattern.contains('*');
            // OpenSearch highlights fields of other types only by their whole names, and with a pattern leaves out those
            // that a highlighter cannot do.
            let is_left_out = is_all
                && (self.mappings.typed_parts(path).is_some()
                    || !matches!(field, FieldType::Text(_) | FieldType::Keyword)
                    || options.highlighter == Highlighter::Vectors && !self.has_places(path));
            glob_matches(&options.pattern, name) && !is_left_out
        })
    }

    /// The words of `values`, those of the field at `path`, that `matchers` find by the analyzers of that field and of
    /// those in `also`.
    fn words(
        &self,
        matchers: &[&Matcher],
        values: &[Cow<'_, str>],
        (path, also): (&str, &[Cow<'_, str>]),
        last: Option<i32>,
    ) -> (Texts, Vec<Word>) {
        let texts = Texts::of(values);
        let mut sought = Sought::by(matchers);
        let mut words = Vec::new();
        for path in also.iter().map(AsRef::as_ref).chain([path]) {
            let tokens = match fields::lookup(&self.mappings, path) {
                Some(FieldType::Text(field)) => split(values, field),
                Some(FieldType::Keyword) => self.whole(path, values),
                _ => continue,
            };
            // OpenSearch then does not read the text again.
            let is_kept = self.mappings.keeps_vectors(path)
                || self.mappings.keeps_offsets(path) && !sought.has_patterns();
            let last = last.filter(|_| !is_kept);
            for found in sought.among(&tokens) {
                let token = &tokens[found.token];
                let is_within = last.is_none_or(|last| length::is_within(token, values, last));
                if token.start < token.end && is_within {
                    words.push(Word {
                        value: token.value,
                        start: texts.unit(token.value, token.start),
                        end: texts.unit(token.value, token.end),
                        term: found.term,
                        count: found.count,
                    });
                }
            }
        }
        words.sort_unstable();
        (texts, words)
    }

    /// Adds the fragments of the field at `path` to `out` as `name`, if it has any.
    fn field(
        &self,
        (name, path): (&str, &str),
        field: &FieldType,
        values: &Values<'_>,
        out: &mut Shown,
    ) -> Result<(), IndexError> {
        let options = self.options(name, path, field);
        let Some((at, options)) = options.filter(|_| self.mappings.is_indexed(path)) else {
            return Ok(());
        };
        if !matches!(field, FieldType::Text(_) | FieldType::Keyword) {
            return Ok(());
        }
        self.check_field((name, path), field, options)?;
        let also: Vec<_> = options
            .matched
            .iter()
            .map(|name| self.mappings.target(name))
            .collect();
        let matchers = self.own[at].as_ref().unwrap_or(&self.matchers).iter();
        let matchers: Vec<&Matcher> = matchers
            .filter(|matcher| {
                !options.require_field_match
                    || matcher.field == path
                    || also.iter().any(|also| *also == matcher.field)
            })
            .collect();
        if options.highlighter == Highlighter::Plain {
            let matchers: Vec<&Matcher> = matchers
                .into_iter()
                .filter(|matcher| !options.require_field_match || matcher.field == path)
                .collect();
            return self.plain((name, path), (field, options), values, &matchers, out);
        }
        if matchers.is_empty() && options.no_match_size <= 0 {
            return Ok(());
        }
        if self.mappings.keeps_offsets(path) {
            length::check(self.longest, options, None)?;
        } else {
            let read = length::Read {
                name,
                values: &values.texts,
                doc: out.doc,
            };
            length::check(self.longest, options, Some(&read))?;
        }
        let is_whole = matches!(field, FieldType::Keyword);
        let sent = values;
        let known: Values<'_>;
        let values = if is_whole {
            known = self.known(path, values);
            &known
        } else {
            values
        };
        let (texts, mut words) =
            self.words(&matchers, &values.texts, (path, &also), options.last_start);
        let fragments = shown::fragments(&texts, &words, options, (is_whole, self.highlight.html));
        if fragments.is_empty() {
            return Ok(());
        }
        out.fragments.insert(name.to_owned(), fragments.into());
        if options.offsets && !words.is_empty() {
            if is_whole {
                // The places are those in the value as it was sent, before its field's normalizer.
                for word in &mut words {
                    word.end = sent.at(values.places[word.value]).encode_utf16().count();
                }
            }
            let offsets = shown::offsets(&words, &values.places);
            out.offsets.insert(name.to_owned(), offsets);
        }
        Ok(())
    }

    /// Adds what [`plain`] shows of the field at `path` to `out` as `name`.
    fn plain(
        &self,
        (name, path): (&str, &str),
        (field, options): (&FieldType, &FieldOptions),
        values: &Values<'_>,
        matchers: &[&Matcher],
        out: &mut Shown,
    ) -> Result<(), IndexError> {
        let known: Values<'_>;
        let values = if matches!(field, FieldType::Keyword) {
            known = self.known(path, values);
            &known.texts
        } else {
            &values.texts
        };
        length::check(self.longest, options, None)?;
        length::check_each(self.longest, options, (name, &out.id), values)?;
        let read = values
            .iter()
            .map(|value| length::cut(value, options.last_start));
        let read: Vec<Cow<'_, str>> = read.map(Cow::Borrowed).collect();
        let tokens: Vec<Vec<Token<'_>>> = read
            .iter()
            .map(|value| self.alone(path, field, value))
            .collect();
        let style = (options, self.highlight.html);
        let mut fragments = plain::fragments(&Texts::of(&read), &tokens, matchers, style);
        if fragments.is_empty()
            && let (Some(first), 1..) = (values.first(), options.no_match_size)
        {
            let tokens = self.alone(path, field, first);
            fragments.extend(plain::beginning(first, &tokens, options.no_match_size));
        }
        if !fragments.is_empty() {
            let fragments: Vec<Value> = fragments.into_iter().map(Value::String).collect();
            out.fragments.insert(name.to_owned(), fragments.into());
        }
        Ok(())
    }
}

/// The tokens of a `text` field, at the positions the index has them.
fn split<'a>(values: &[Cow<'_, str>], field: &TextField) -> Vec<Token<'a>> {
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
