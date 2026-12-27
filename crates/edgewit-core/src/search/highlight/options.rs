//! The settings of `highlight` and of each of its fields.

use super::{super::query, super::query::Query, length, params};
use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node},
};

const FRAGMENT_SIZE: i32 = 100;
const FRAGMENTS: i32 = 5;

/// OpenSearch's name for the numbers of settings that nobody gave.
const UNSET: i32 = -1;

/// `tags_schema: styled` has ten opening tags, of which the `unified` highlighter takes the first.
const STYLED: &str = r#"<em class="hlt1">"#;

/// The settings of the fields that match a pattern.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldOptions {
    pub pattern: String,
    pub pre_tag: String,
    pub post_tag: String,
    /// How long a fragment is to be; below one, as long as its sentence.
    pub fragment_size: i32,
    /// `0`: each value as one fragment.
    pub number_of_fragments: i32,
    /// How much of a value to show when nothing in it is marked.
    pub no_match_size: i32,
    /// `require_field_match` (default `true`): only fields a query clause names are marked.
    pub require_field_match: bool,
    /// `order: score`: the best fragment first.
    pub by_score: bool,
    pub scanner: Scanner,
    pub highlighter: Highlighter,
    pub fragmenter: Fragmenter,
    /// `highlight_query`: what to mark instead of what the search looks for.
    pub query: Option<Box<Query>>,
    /// `matched_fields`: the fields whose words are marked in this one.
    pub matched: Vec<String>,
    /// `offsets`, which OpenSearch does not have: show where the marked words stand in the values too.
    pub offsets: bool,
    /// `max_analyzer_offset`: only the words that start this far into a value or before are marked.
    pub last_start: Option<i32>,
}

/// `boundary_scanner`: where a fragment may begin and end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scanner {
    /// At the characters of `boundary_chars`, which only `fvh` knows.
    Chars,
    Word,
    #[default]
    Sentence,
}

/// `type`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Highlighter {
    #[default]
    Unified,
    Plain,
    /// `fvh`, whose fragments are cut as those of `unified`, for fields with the places of their words.
    Vectors,
    Unknown(String),
}

/// `fragmenter`: how `plain` cuts a value.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Fragmenter {
    /// At every so many characters.
    Simple,
    /// The same, but not within words that are looked for together, and not near the end.
    #[default]
    Span,
    Unknown(String),
}

/// The settings that a request gives.
#[derive(Debug, Clone, Default)]
pub(super) struct Given {
    pre_tags: Option<Vec<String>>,
    post_tags: Option<Vec<String>>,
    fragment_size: Option<i32>,
    number_of_fragments: Option<i32>,
    no_match_size: Option<i32>,
    require_field_match: Option<bool>,
    by_score: Option<bool>,
    scanner: Option<Scanner>,
    highlighter: Option<Highlighter>,
    fragmenter: Option<Fragmenter>,
    query: Option<Box<Query>>,
    matched: Vec<String>,
    offsets: Option<bool>,
    last_start: Option<i32>,
}

impl Given {
    /// Reads a setting that a field has and the whole request too; `false` for one that is not such.
    pub fn read(&mut self, entry: &Field, parser: &str) -> Result<bool, IndexError> {
        let number = |entry| length::read(entry, parser).map(|n| Some(n).filter(|n| *n != UNSET));
        let flag = || params::flag(parser, entry).map(Some);
        match entry.name.as_str() {
            "pre_tags" => self.pre_tags = Some(strings(entry, parser)?),
            "post_tags" => self.post_tags = Some(strings(entry, parser)?),
            "fragment_size" => self.fragment_size = number(entry)?,
            "number_of_fragments" => self.number_of_fragments = number(entry)?,
            "no_match_size" => self.no_match_size = number(entry)?,
            "max_analyzer_offset" => self.last_start = Some(length::read(entry, parser)?),
            "require_field_match" => self.require_field_match = flag()?,
            "offsets" => self.offsets = flag()?,
            "order" => {
                let order = params::string(parser, entry)?;
                self.by_score = Some(order.eq_ignore_ascii_case("score"));
            }
            "boundary_scanner" => {
                let name = params::string(parser, entry)?;
                let scanner =
                    Scanner::parse(&name).map_err(|why| params::failed(parser, entry, why))?;
                self.scanner = Some(scanner);
            }
            "type" => {
                let name = params::string(parser, entry)?;
                self.highlighter = Some(Highlighter::parse(name));
            }
            "highlight_query" => {
                if !matches!(entry.value.kind, Kind::Object(_)) {
                    return Err(params::refused(parser, entry));
                }
                let query = query::parse(&entry.value);
                let query = query.map_err(|why| {
                    let what = "failed to parse field [highlight_query]";
                    let at = why.place().unwrap_or(super::stop(&entry.value));
                    IndexError::x_content(at, parser, what, Some(why))
                })?;
                self.query = Some(Box::new(query));
            }
            "fragmenter" => {
                let name = params::string(parser, entry)?;
                self.fragmenter = Some(match name.as_str() {
                    "simple" => Fragmenter::Simple,
                    "span" => Fragmenter::Span,
                    _ => Fragmenter::Unknown(name),
                });
            }
            // The settings of `fvh`, those that change nothing in OpenSearch either, and `force_source`,
            // because the values come from `_source` anyway.
            "boundary_chars" | "boundary_scanner_locale" => {
                params::string(parser, entry)?;
            }
            "boundary_max_scan" | "phrase_limit" => {
                length::read(entry, parser)?;
            }
            "force_source" | "highlight_filter" => {
                params::flag(parser, entry)?;
            }
            "options" => {
                if !matches!(entry.value.kind, Kind::Object(_)) {
                    return Err(params::refused(parser, entry));
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Reads a setting that only a field has.
    pub fn read_own(&mut self, entry: &Field, parser: &str) -> Result<bool, IndexError> {
        match entry.name.as_str() {
            "matched_fields" => self.matched = strings(entry, parser)?,
            // One of `fvh`.
            "fragment_offset" => {
                length::read(entry, parser)?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Reads `tags_schema`.
    pub fn schema(&mut self, entry: &Field) -> Result<(), IndexError> {
        let pre = match params::string(super::ALL, entry)?.as_str() {
            "default" => "<em>",
            "styled" => STYLED,
            other => {
                let why = IndexError::illegal_argument(format!("Unknown tag schema [{other}]"));
                return Err(params::failed(super::ALL, entry, why));
            }
        };
        self.pre_tags = Some(vec![pre.to_owned()]);
        self.post_tags = Some(vec!["</em>".to_owned()]);
        Ok(())
    }

    /// Refuses `pre_tags` without `post_tags` in the object `node`.
    pub fn check_tags(&self, node: &Node) -> Result<(), IndexError> {
        if self.pre_tags.is_some() && self.post_tags.is_none() {
            return Err(IndexError::parsing(
                "pre_tags are set but post_tags are not set",
                node.end,
            ));
        }
        Ok(())
    }

    /// These settings, and those of `defaults` that are not among them.
    pub fn or(self, defaults: &Self) -> Self {
        Self {
            pre_tags: self.pre_tags.or_else(|| defaults.pre_tags.clone()),
            post_tags: self.post_tags.or_else(|| defaults.post_tags.clone()),
            fragment_size: self.fragment_size.or(defaults.fragment_size),
            number_of_fragments: self.number_of_fragments.or(defaults.number_of_fragments),
            no_match_size: self.no_match_size.or(defaults.no_match_size),
            require_field_match: self.require_field_match.or(defaults.require_field_match),
            by_score: self.by_score.or(defaults.by_score),
            scanner: self.scanner.or(defaults.scanner),
            highlighter: self.highlighter.or_else(|| defaults.highlighter.clone()),
            fragmenter: self.fragmenter.or_else(|| defaults.fragmenter.clone()),
            query: self.query.or_else(|| defaults.query.clone()),
            matched: self.matched,
            offsets: self.offsets.or(defaults.offsets),
            last_start: self.last_start.or(defaults.last_start),
        }
    }

    /// The settings of the fields that match `pattern`.
    pub fn built(self, pattern: &str) -> FieldOptions {
        let first = |tags: Option<Vec<String>>, default: &str| {
            let first = tags.and_then(|tags| tags.into_iter().next());
            first.unwrap_or_else(|| default.to_owned())
        };
        FieldOptions {
            pattern: pattern.to_owned(),
            pre_tag: first(self.pre_tags, "<em>"),
            post_tag: first(self.post_tags, "</em>"),
            fragment_size: self.fragment_size.unwrap_or(FRAGMENT_SIZE),
            number_of_fragments: self.number_of_fragments.unwrap_or(FRAGMENTS),
            no_match_size: self.no_match_size.unwrap_or(0),
            require_field_match: self.require_field_match.unwrap_or(true),
            by_score: self.by_score.unwrap_or(false),
            scanner: self.scanner.unwrap_or_default(),
            highlighter: self.highlighter.unwrap_or_default(),
            fragmenter: self.fragmenter.unwrap_or_default(),
            query: self.query,
            matched: self.matched,
            offsets: self.offsets.unwrap_or(false),
            last_start: self.last_start,
        }
    }
}

impl Scanner {
    fn parse(name: &str) -> Result<Self, IndexError> {
        let name = name.to_uppercase();
        Ok(match name.as_str() {
            "CHARS" => Self::Chars,
            "WORD" => Self::Word,
            "SENTENCE" => Self::Sentence,
            _ => {
                return Err(IndexError::illegal_argument(format!(
                    "No enum constant org.opensearch.search.fetch.subphase.highlight.HighlightBuilder.\
                     BoundaryScannerType.{name}"
                )));
            }
        })
    }
}

impl Highlighter {
    fn parse(name: String) -> Self {
        match name.as_str() {
            "unified" => Self::Unified,
            "plain" => Self::Plain,
            "fvh" => Self::Vectors,
            _ => Self::Unknown(name),
        }
    }
}

/// A string or an array of them; numbers and booleans in it count as their text, as OpenSearch reads them.
fn strings(entry: &Field, parser: &str) -> Result<Vec<String>, IndexError> {
    let text = |node: &Node| {
        params::item(node).map_err(|why| {
            let what = format!("failed to parse field [{}]", entry.name);
            IndexError::x_content(node.pos, parser, &what, Some(why))
        })
    };
    match &entry.value.kind {
        Kind::Array(items) => items.iter().map(text).collect(),
        Kind::String(_) => text(&entry.value).map(|one| vec![one]),
        _ => Err(params::refused(parser, entry)),
    }
}
