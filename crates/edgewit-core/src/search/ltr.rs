//! The queries of learning to rank (ADR 0347): `sltr` ([`stored`]) and `ltr` ([`inline`]) score a document with a model over
//! the scores that other queries give it ([`ranked`]), and `match_explorer` ([`explorer`]) and `term_stat` ([`term_stat`])
//! score it by what the index knows of the words of a query. [`logging`] shows the scores of the features.
//! <https://docs.opensearch.org/3.10/search-plugins/ltr/index/>

use edgewit_ltr::Refusal;

use super::{
    compile::{Compiled, Context, shard_error},
    nested::candidates,
    query::Query,
    uncreated,
};
use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Kind, Node},
    mapping::Mappings,
    suggest,
};
use explorer::Explorer;
use ranked::Ranked;
use term_stat::TermStat;

pub mod explorer;
pub mod inline;
pub mod logging;
pub mod ranked;
pub mod script;
mod statistics;
pub mod stored;
pub mod term_stat;
pub(crate) mod words;

/// The names of the queries.
pub const NAMES: [&str; 4] = [stored::NAME, inline::NAME, explorer::NAME, term_stat::NAME];

/// A parsed query of learning to rank.
#[derive(Debug, Clone, PartialEq)]
pub enum Ltr {
    /// One that fails on every shard, for this reason.
    Refused(IndexError),
    Ranked(Ranked),
    Explorer(Explorer),
    TermStat(TermStat),
}

impl Ltr {
    /// The queries in it.
    #[must_use]
    pub fn queries(&self) -> Vec<&Query> {
        match self {
            Self::Refused(_) | Self::TermStat(_) => Vec::new(),
            Self::Ranked(ranked) => ranked.queries().collect(),
            Self::Explorer(explorer) => vec![&explorer.query],
        }
    }

    pub fn queries_mut(&mut self) -> Vec<&mut Query> {
        match self {
            Self::Refused(_) | Self::TermStat(_) => Vec::new(),
            Self::Ranked(ranked) => ranked.queries_mut().collect(),
            Self::Explorer(explorer) => vec![&mut explorer.query],
        }
    }

    /// Whether scripts score some of its features.
    #[must_use]
    pub fn has_scripts(&self) -> bool {
        matches!(self, Self::Ranked(ranked) if ranked.has_scripts())
    }

    /// The fields it reads, or `None` when it may read any.
    #[must_use]
    pub fn reads(&self) -> Option<Vec<&str>> {
        if let Self::TermStat(query) = self {
            return Some(query.fields());
        }
        if self.has_scripts() {
            return None;
        }
        let fields = self.queries().into_iter().map(candidates::reads);
        Some(fields.collect::<Option<Vec<_>>>()?.concat())
    }

    /// What Lucene calls it.
    #[must_use]
    pub fn class(&self) -> &'static str {
        match self {
            Self::Refused(_) | Self::Ranked(_) => "RankerQuery",
            Self::Explorer(_) => "ExplorerQuery",
            Self::TermStat(_) => "TermStatQuery",
        }
    }
}

/// Parses the query `name`, one of [`NAMES`].
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for a body that is no such query.
pub fn parse(name: &str, body: &Node) -> Result<Query, IndexError> {
    let parsed = match name {
        stored::NAME => stored::parse(body)?,
        inline::NAME => return inline::parse(body),
        explorer::NAME => explorer::parse(body)?,
        _ => term_stat::parse(body)?,
    };
    Ok(Query::Ltr(Box::new(parsed)))
}

/// `query` on a shard.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for one that cannot be built, and those of the queries in it.
pub fn compile(ctx: &Context<'_>, query: &Ltr) -> Result<Compiled, IndexError> {
    match query {
        Ltr::Refused(why) => Err(on_shard(ctx, why)),
        Ltr::Ranked(ranked) => ranked::compile(ctx, ranked),
        Ltr::Explorer(explorer) => explorer::compile(ctx, explorer),
        Ltr::TermStat(query) => term_stat::compile(ctx, query),
    }
}

/// `query` as Lucene shows it.
#[must_use]
pub fn describe(mappings: &Mappings, query: &Ltr) -> String {
    match query {
        Ltr::Refused(_) | Ltr::Ranked(_) => "rankerquery:".to_owned(),
        Ltr::Explorer(explorer) => super::describe::describe(&explorer.query, mappings),
        Ltr::TermStat(_) => "null".to_owned(),
    }
}

/// `why`, as the shard of `ctx` says it.
fn on_shard(ctx: &Context<'_>, why: &IndexError) -> IndexError {
    if why.kind != ErrorKind::QueryShardException {
        return uncreated::by(ctx, why.clone());
    }
    let cause = why
        .detail
        .as_ref()
        .and_then(|detail| detail.caused_by.clone());
    let error = shard_error(ctx, why.reason.clone());
    cause.map_or_else(
        || error.clone(),
        |cause| error.clone().with_caused_by(cause),
    )
}

/// `refusal` as an error.
#[must_use]
pub fn error(refusal: Refusal) -> IndexError {
    let kind = match refusal.kind {
        "parsing_exception" => ErrorKind::ParsingException,
        "x_content_parse_exception" => ErrorKind::XContentParseException,
        "json_parse_exception" => ErrorKind::JsonParseException,
        "script_exception" => ErrorKind::ScriptException,
        "parse_exception" => ErrorKind::ParseException,
        "exception" => ErrorKind::Exception,
        _ => ErrorKind::IllegalArgumentException,
    };
    let known = IndexError::of(kind, refusal.reason);
    match refusal.cause {
        Some(cause) => known.with_caused_by(error(*cause)),
        None => known,
    }
}

/// The error for the parameter `field` of the query `name`, which has a value of the wrong type.
fn unfit(name: &str, field: &Field) -> IndexError {
    let what = format!(
        "{} doesn't support values of type: {}",
        field.name,
        field.value.token()
    );
    let cause = IndexError::x_content(field.value.pos, name, &what, None);
    IndexError::parsing(cause.reason.clone(), field.value.pos).with_caused_by(cause)
}

/// The error for a parameter that the query `name` does not have.
fn unknown(name: &str, field: &Field) -> IndexError {
    let cause = suggest::unknown_field(name, field);
    IndexError::parsing(cause.reason.clone(), field.value.pos).with_caused_by(cause)
}

/// The text that a parameter of the query `name` is.
fn text(name: &str, field: &Field) -> Result<String, IndexError> {
    match &field.value.kind {
        Kind::String(text) => Ok(text.clone()),
        _ => Err(unfit(name, field)),
    }
}

/// The texts that a parameter of the query `name` is: a list, or one alone.
fn texts(name: &str, field: &Field) -> Result<Vec<String>, IndexError> {
    let Kind::Array(items) = &field.value.kind else {
        return Ok(vec![text(name, field)?]);
    };
    let items = items.iter().map(|item| match &item.kind {
        Kind::String(text) => Ok(text.clone()),
        Kind::Number(_) | Kind::Bool(_) => Ok(item.as_text()),
        _ => Err(unfit(name, field)),
    });
    items.collect()
}

/// The error for a query without the parameter `name`.
fn mandatory(body: &Node, name: &str) -> IndexError {
    IndexError::parsing(format!("Field [{name}] is mandatory."), body.end)
}

#[cfg(test)]
mod tests;
