//! `intervals`: documents with words, patterns and combinations of them in a given order, or a given distance from one
//! another (ADR 0245). What stands where is found as Lucene's interval queries find it: only the shortest places, one
//! after the other.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/intervals/>

use tantivy::query::EmptyQuery;

use self::{
    build::Builder,
    choice::Choice,
    query::IntervalsQuery,
    source::{Alike, Source},
};
use super::{
    compile::{Compiled, Context},
    fuzzy::Fuzziness,
    highlight::terms::Word,
    limits::max_clauses,
    term_pattern::{Kind, Matcher, TermPattern},
    uncreated,
};
use crate::{
    error::{ErrorKind, IndexError},
    fields,
    mapping::{FieldType, Mappings},
    painless::Definition,
};

mod build;
mod choice;
mod parse;
mod places;
mod query;
mod shown;
mod source;
#[cfg(test)]
mod tests;

pub use parse::parse;

/// Documents with the places of `rule` in `field`.
#[derive(Debug, Clone, PartialEq)]
pub struct Intervals {
    pub field: String,
    pub rule: Rule,
    pub boost: f32,
}

/// What to look for.
#[derive(Debug, Clone, PartialEq)]
pub enum Rule {
    /// The words of a text.
    Match {
        query: String,
        together: Together,
        analyzer: Option<String>,
        use_field: Option<String>,
        filter: Option<Box<Filter>>,
    },
    AnyOf {
        rules: Vec<Rule>,
        filter: Option<Box<Filter>>,
    },
    AllOf {
        rules: Vec<Rule>,
        together: Together,
        filter: Option<Box<Filter>>,
    },
    /// Any word like `text`.
    Like {
        like: Like,
        text: String,
        analyzer: Option<String>,
        use_field: Option<String>,
    },
}

/// How the parts of a rule lie to one another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Together {
    /// How many words may be between them; any number for `-1`.
    pub max_gaps: i32,
    pub mode: Mode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Ordered,
    /// In any order, also one within the other.
    Unordered,
    UnorderedNoOverlap,
}

/// How a word may be like a text.
#[derive(Debug, Clone, PartialEq)]
pub enum Like {
    /// A `prefix`, `wildcard` or `regexp`, and how many words it may stand for.
    Pattern {
        kind: Kind,
        case_insensitive: bool,
        max_expansions: Option<usize>,
    },
    Fuzzy {
        fuzziness: Fuzziness,
        prefix_length: i32,
        transpositions: bool,
    },
}

/// Which places of a rule count.
#[derive(Debug, Clone, PartialEq)]
pub enum Filter {
    /// Those that lie to the places of another `rule` as `relation` says.
    Lies { relation: String, rule: Rule },
    /// Those that a script takes.
    Script(Definition),
}

impl Filter {
    fn rule(&self) -> Option<&Rule> {
        match self {
            Self::Lies { rule, .. } => Some(rule),
            Self::Script(_) => None,
        }
    }
}

impl Intervals {
    /// The fields it reads.
    #[must_use]
    pub fn fields(&self) -> Vec<&str> {
        let mut fields = vec![self.field.as_str()];
        self.rule.add_fields(&mut fields);
        fields
    }
}

impl Rule {
    fn add_fields<'a>(&'a self, fields: &mut Vec<&'a str>) {
        let (rules, field, filter) = match self {
            Self::Match {
                use_field, filter, ..
            } => (&[][..], use_field.as_ref(), filter.as_ref()),
            Self::Like { use_field, .. } => (&[][..], use_field.as_ref(), None),
            Self::AnyOf { rules, filter } | Self::AllOf { rules, filter, .. } => {
                (rules.as_slice(), None, filter.as_ref())
            }
        };
        fields.extend(field.map(String::as_str));
        let filter = filter.and_then(|filter| filter.rule());
        for rule in rules.iter().chain(filter) {
            rule.add_fields(fields);
        }
    }

    /// Whether every `use_field` in it, those of filters aside, is one of the index.
    fn is_mapped(&self, mappings: &Mappings) -> bool {
        match self {
            Self::Match { use_field, .. } | Self::Like { use_field, .. } => {
                let mut field = use_field.iter();
                field.all(|field| is_mapped(mappings, field))
            }
            Self::AnyOf { rules, .. } | Self::AllOf { rules, .. } => {
                rules.iter().all(|rule| rule.is_mapped(mappings))
            }
        }
    }

    /// Does `with` for the name of each `use_field` in it.
    pub fn each_field(&mut self, with: &mut impl FnMut(&mut String)) {
        let filter = match self {
            Self::Match {
                use_field, filter, ..
            } => {
                use_field.iter_mut().for_each(&mut *with);
                filter
            }
            Self::Like { use_field, .. } => {
                use_field.iter_mut().for_each(with);
                return;
            }
            Self::AnyOf { rules, filter } | Self::AllOf { rules, filter, .. } => {
                for rule in rules {
                    rule.each_field(with);
                }
                filter
            }
        };
        if let Some(Filter::Lies { rule, .. }) = filter.as_deref_mut() {
            rule.each_field(with);
        }
    }
}

fn is_mapped(mappings: &Mappings, field: &str) -> bool {
    !matches!(
        fields::lookup(mappings, field),
        None | Some(FieldType::Object(_))
    )
}

/// `query` on this shard.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a field that is no `text` or has no positions, and for combinations that
/// come to too many; `illegal_state_exception` for a pattern that too many words are like.
pub fn compile(ctx: &Context<'_>, query: &Intervals) -> Result<Compiled, IndexError> {
    let mappings = ctx.mappings;
    if !(is_mapped(mappings, &query.field) && query.rule.is_mapped(mappings)) {
        return Ok(Box::new(EmptyQuery));
    }
    let builder = Builder {
        mappings,
        index: Some((ctx.searcher, ctx.schema.text)),
        script: &|definition| Choice::on(ctx, definition),
    };
    let source = builder
        .rule(&query.rule, &query.field)
        .map_err(|error| match error.kind {
            ErrorKind::IllegalArgumentException
            | ErrorKind::NumberFormatException
            | ErrorKind::ResourceNotFoundException
            | ErrorKind::ScriptException => uncreated::by(ctx, error),
            _ => error,
        })?;
    Ok(Box::new(IntervalsQuery {
        text: ctx.schema.text,
        field: query.field.clone(),
        source,
        boost: query.boost,
    }))
}

/// `query` as Lucene shows it, without its boost; `None` when it finds nothing on an index with these `mappings`.
#[must_use]
pub fn describe(mappings: &Mappings, query: &Intervals) -> Option<String> {
    let source = outline(mappings, query)?;
    Some(format!("{}:{source}", query.field))
}

/// How many clauses Lucene counts in `query`.
#[must_use]
pub fn leaves(mappings: &Mappings, query: &Intervals) -> usize {
    outline(mappings, query).map_or(0, |source| source.leaves())
}

/// The words that `query` looks for, each with its field. They are marked wherever they are, as in OpenSearch.
#[must_use]
pub fn words(mappings: &Mappings, query: &Intervals) -> Vec<(String, Word)> {
    let mut words = Vec::new();
    if let Some(source) = outline(mappings, query) {
        source.each_word(&query.field, &mut |field, source| {
            words.extend(marked(source).map(|word| (field.to_owned(), word)));
        });
    }
    words
}

fn marked(source: &Source) -> Option<Word> {
    match source {
        Source::Word(word) => Some(Word::Exact(word.clone())),
        Source::Words {
            like: Alike::Near { word, rule, .. },
            ..
        } => Some(Word::Fuzzy(word.clone(), *rule)),
        Source::Words {
            like:
                Alike::Pattern {
                    kind,
                    value,
                    case_insensitive,
                },
            ..
        } => {
            let matcher = Matcher::new(&TermPattern {
                kind: *kind,
                field: String::new(),
                value: value.clone(),
                case_insensitive: *case_insensitive,
                rewrite: None,
                boost: 1.0,
            });
            matcher.ok().map(Word::Pattern)
        }
        _ => None,
    }
}

/// What `query` looks for, without the words that its patterns stand for.
fn outline(mappings: &Mappings, query: &Intervals) -> Option<Source> {
    if !(is_mapped(mappings, &query.field) && query.rule.is_mapped(mappings)) {
        return None;
    }
    let builder = Builder {
        mappings,
        index: None,
        script: &|definition| Ok(Choice::outline(definition)),
    };
    builder.rule(&query.rule, &query.field).ok()
}

/// Lucene's error for more combinations than the clauses that a query may have.
fn too_many() -> IndexError {
    IndexError::illegal_argument("Too many disjunctions to expand")
}

/// Whether a query may not hold `leaves` clauses.
fn is_over(leaves: usize) -> bool {
    leaves > max_clauses().saturating_add(1)
}
