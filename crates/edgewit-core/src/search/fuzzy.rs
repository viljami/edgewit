//! `fuzzy` and the `term~2` of `query_string` (ADR 0080): the terms of a `keyword` or `text` field within an edit
//! distance of a term, scored as [`rewrite`] says, by default the best
//! `max_expansions` terms by similarity, each a BM25 term query boosted by its similarity, all with the largest document
//! frequency among them.
//! <https://docs.opensearch.org/3.10/query-dsl/term/fuzzy/>

use tantivy::{
    Term,
    query::{ConstScoreQuery, EmptyQuery, TermSetQuery},
};

use super::{
    column::among::Among,
    compile::{Compiled, Context, shard_error},
    dis_max::DisMax,
    full_text::{one_field, text},
    query::{self, Query, boost, unsupported},
    refused::Refused,
    rewrite::{self, Method},
    uncreated,
};
use crate::{
    analysis::Analyzer,
    error::IndexError,
    fields,
    json_tree::{Kind, Node},
    mapping::{FieldType, Mappings},
};

pub(super) mod automaton;
pub mod keyword;
mod options;
mod params;
pub mod terms;

pub use options::{Fuzziness, Options};
pub use params::Params;
pub use terms::{Rule, edits};

/// A fuzzy term on one field, or, from `query_string`, on several combined as `dis_max`.
#[derive(Debug, Clone, PartialEq)]
pub struct Fuzzy {
    /// The fields and their boosts.
    pub fields: Vec<(String, f32)>,
    pub value: String,
    pub options: Options,
    /// How the term is written for a `text` field.
    pub letters: Letters,
    /// Fields that cannot be searched for the term are skipped.
    pub lenient: bool,
    pub tie_breaker: f32,
    pub boost: f32,
}

/// The letters a fuzzy term is written in, to be compared with the tokens of a `text` field.
#[derive(Debug, Clone, PartialEq)]
pub enum Letters {
    /// As the request has it.
    AsGiven,
    /// Those of the field's analyzer: a term of `query_string`.
    Field,
    /// Those of the analyzer that a `query_string` names.
    Of(Analyzer),
}

impl Fuzzy {
    /// The term to look for in `field`.
    #[must_use]
    pub fn value_on(&self, mappings: &Mappings, field: &str) -> String {
        let analyzer = match (fields::lookup(mappings, field), &self.letters) {
            (Some(FieldType::Text(text)), Letters::Field) => text.search_analyzer(),
            (Some(FieldType::Text(_)), Letters::Of(analyzer)) => analyzer.clone(),
            _ => return mappings.normalize(field, self.value.clone()),
        };
        analyzer.normalize(&self.value)
    }
}

/// Parses `{"fuzzy": {"field": "value"}}` and its long form.
///
/// # Errors
///
/// OpenSearch's errors for several fields, an unknown parameter, a missing value or an invalid fuzziness.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    query::no_list("fuzzy", body)?;
    let field = one_field("fuzzy", body)?;
    let mut parsed = Fuzzy {
        fields: vec![(field.name.clone(), 1.0)],
        value: String::new(),
        options: Options::default(),
        letters: Letters::AsGiven,
        lenient: false,
        tie_breaker: 0.0,
        boost: 1.0,
    };
    let (mut value, mut bad_rewrite) = (None, None);
    match field.value.fields() {
        Some(params) => {
            for param in params {
                let node = &param.value;
                match param.name.as_str() {
                    name @ ("value" | "rewrite") if node.to_value().is_null() => {
                        return Err(IndexError::parsing(
                            format!("[fuzzy] unexpected token [VALUE_NULL] after [{name}]"),
                            node.pos,
                        ));
                    }
                    "value" if matches!(node.kind, Kind::Array(_) | Kind::Object(_)) => {
                        let token = node.token();
                        let why = format!("[fuzzy] unexpected token [{token}] after [value]");
                        return Err(IndexError::parsing(why, node.pos));
                    }
                    "value" => value = Some(text(node)),
                    "boost" => parsed.boost = boost("fuzzy", node)?,
                    "rewrite" => match Method::parse(&text(node)) {
                        Ok(method) => parsed.options.rewrite = Some(method),
                        Err(reason) => bad_rewrite = Some(reason),
                    },
                    "_name" => {}
                    name => {
                        if !parsed.options.set("fuzzy", name, node)? {
                            return Err(unsupported("fuzzy", param));
                        }
                    }
                }
            }
        }
        None if field.value.to_value().is_null() => {
            return Err(IndexError::illegal_argument("query value cannot be null"));
        }
        None => value = Some(text(&field.value)),
    }
    parsed.value =
        value.ok_or_else(|| IndexError::illegal_argument("query value cannot be null"))?;
    Ok(match bad_rewrite {
        Some(reason) => Refused::query(Some(&field.name), reason),
        None => Query::Fuzzy(parsed),
    })
}

/// A field a fuzzy term is searched in on a shard.
struct Target<'q> {
    field: Field,
    path: &'q str,
    value: String,
    /// How the terms it finds are scored.
    method: Method,
    boost: f32,
}

/// The fields of `query` that this shard has.
fn targets<'q>(
    ctx: &Context<'_>,
    query: &'q Fuzzy,
    method: Method,
) -> Result<Vec<Target<'q>>, IndexError> {
    let mut targets = Vec::new();
    for (path, weight) in &query.fields {
        let field = match fields::lookup(ctx.mappings, path) {
            None | Some(FieldType::Object(_)) => continue,
            Some(_)
                if query.lenient
                    && !ctx.allows_expensive
                    && super::expensive::reads_words(ctx, path) =>
            {
                continue;
            }
            Some(FieldType::Keyword) => Field::Keyword,
            Some(FieldType::Text(_)) => Field::Text,
            Some(_) if query.lenient => continue,
            Some(other) => {
                return Err(failed(
                    ctx,
                    &format!(
                        "Can only use fuzzy queries on keyword and text fields - not on [{path}] which is of type [{}]",
                        ctx.mappings.type_name(path, other)
                    ),
                ));
            }
        };
        match super::compile::access::check_words(ctx, path, "fuzzy") {
            Err(_) if query.lenient => continue,
            checked => checked?,
        }
        targets.push(Target {
            field,
            path,
            // Lucene scans the doc values of a field without an index, and scores every match the same.
            method: if ctx.mappings.is_indexed(path) {
                method
            } else {
                Method::Constant
            },
            value: query.value_on(ctx.mappings, path),
            boost: query.boost * weight,
        });
    }
    Ok(targets)
}

fn failed(ctx: &Context<'_>, reason: &str) -> IndexError {
    uncreated::refused(ctx, reason)
}

/// The rule for the terms of `query`, and how they are scored.
fn rule(ctx: &Context<'_>, query: &Fuzzy) -> Result<(Rule, Method), IndexError> {
    let options = query.options;
    let prefix_length = usize::try_from(options.prefix_length)
        .map_err(|_| failed(ctx, "prefixLength cannot be negative."))?;
    let max_expansions = u32::try_from(options.max_expansions)
        .ok()
        .filter(|size| *size > 0)
        .ok_or_else(|| failed(ctx, "maxExpansions must be positive."))?;
    let rule = Rule {
        max_edits: options.fuzziness.distance(&query.value),
        prefix_length,
        transpositions: options.transpositions,
    };
    Ok((rule, options.method(max_expansions)))
}

/// `query` on a shard.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for a field that is neither `keyword` nor `text`, a negative prefix length
/// or no expansions.
pub fn compile(ctx: &Context<'_>, query: &Fuzzy) -> Result<Compiled, IndexError> {
    let (rule, method) = rule(ctx, query)?;
    let mut compiled = targets(ctx, query, method)?
        .iter()
        .map(|target| target.compile(ctx, rule))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(match compiled.len() {
        0 => Box::new(EmptyQuery),
        1 => compiled.remove(0),
        _ => Box::new(DisMax {
            queries: compiled,
            tie_breaker: query.tie_breaker,
            boost: 1.0,
        }),
    })
}

/// The clauses `query` is on a shard, as the path and the text of each term it finds; without `find`, which looks for
/// them, as many as it may find.
///
/// # Errors
///
/// Those of [`compile`].
pub fn clauses(
    ctx: &Context<'_>,
    query: &Fuzzy,
    find: bool,
) -> Result<Vec<(String, String)>, IndexError> {
    let (rule, method) = rule(ctx, query)?;
    let mut clauses = Vec::new();
    for target in targets(ctx, query, method)? {
        let path = target.path.to_owned();
        match target.method.sought() {
            Some(_) if find => {
                let found = target.find(ctx, rule)?;
                clauses.extend(found.into_iter().map(|term| (path.clone(), term.text)));
            }
            Some(size) if rule.max_edits > 0 => {
                clauses.resize(clauses.len() + size, (path, target.value));
            }
            _ => clauses.push((path, target.value)),
        }
    }
    Ok(clauses)
}

/// The words that `query` finds on a shard, however they are scored: all of them, unless its `rewrite` keeps the best.
///
/// # Errors
///
/// Those of [`compile`], and Lucene's for more words than a `bool` may hold.
pub fn words(ctx: &Context<'_>, query: &Fuzzy) -> Result<Vec<String>, IndexError> {
    let (rule, method) = rule(ctx, query)?;
    let mut words = Vec::new();
    for mut target in targets(ctx, query, method)? {
        if target.method.is_constant() {
            target.method = Method::Boolean;
        }
        let found = target.find(ctx, rule)?;
        words.extend(found.into_iter().map(|term| term.text));
    }
    Ok(words)
}

/// The two kinds of field a fuzzy term reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Keyword,
    Text,
}

impl Target<'_> {
    /// The index's field that holds the terms.
    fn indexed(&self, ctx: &Context<'_>) -> tantivy::schema::Field {
        match self.field {
            Field::Keyword => ctx.schema.fields,
            Field::Text => ctx.schema.text,
        }
    }

    fn has_terms(&self, ctx: &Context<'_>) -> bool {
        self.field == Field::Text || ctx.mappings.has_terms(self.path)
    }

    fn term(&self, ctx: &Context<'_>, text: &str) -> Term {
        let mut term = Term::from_field_json_path(self.indexed(ctx), self.path, true);
        term.append_type_and_str(text);
        term
    }

    fn find(&self, ctx: &Context<'_>, rule: Rule) -> Result<Vec<terms::Expanded>, IndexError> {
        let base = self.term(ctx, "");
        let base = base.serialized_value_bytes();
        let from = if self.has_terms(ctx) {
            terms::From::Terms(self.indexed(ctx), base)
        } else {
            terms::From::Column(self.path)
        };
        let found = terms::expand(ctx.searcher, from, &self.value, rule, self.method.sought())
            .map_err(|error| shard_error(ctx, error.to_string()))?;
        self.method.check(found.len())?;
        Ok(found)
    }

    fn compile(&self, ctx: &Context<'_>, rule: Rule) -> Result<Compiled, IndexError> {
        let (field, path, boost) = (self.indexed(ctx), self.path, self.boost);
        let term_of = |text: &str| self.term(ctx, text);
        let found = self.find(ctx, rule)?;
        if found.is_empty() {
            return Ok(Box::new(EmptyQuery));
        }
        if !self.has_terms(ctx) {
            let among = Among {
                path: path.to_owned(),
                texts: found.into_iter().map(|term| term.text).collect(),
            };
            return Ok(Box::new(ConstScoreQuery::new(Box::new(among), boost)));
        }
        if self.method.is_constant() {
            let terms = found.iter().map(|term| term_of(&term.text));
            return Ok(Box::new(ConstScoreQuery::new(
                Box::new(TermSetQuery::new(terms)),
                boost,
            )));
        }
        let terms = found
            .iter()
            .map(|term| (term_of(&term.text), boost * term.weight()));
        rewrite::scored(ctx, (field, path), terms.collect(), self.method)
    }
}

#[cfg(test)]
mod tests;
