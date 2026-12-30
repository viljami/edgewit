//! A span query on a shard.

use serde_json::Value;
use tantivy::{Term, query::EmptyQuery};

use super::{
    Like, Rule, SpanQuery, shown,
    words::{self, has_places},
};
use crate::{
    error::{ErrorKind, IndexError},
    fields,
    mapping::{FieldType, words::STARTS},
    search::{
        bm25::spans::Placed,
        compile::{self, Compiled, Context, access::searched, keyword_term, text},
        derived,
        spans::{self, Part},
        text::{doc_freq, text_term},
        uncreated,
    },
};

/// `query` on this shard.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` for clauses on more than one field, for a gap where no order is, and for a field
/// whose values are no words; its `illegal_state_exception` for words without positions.
pub fn compile(ctx: &Context<'_>, query: &SpanQuery) -> Result<Compiled, IndexError> {
    let Some(mut part) = part(ctx, &query.rule)? else {
        return Ok(Box::new(EmptyQuery));
    };
    // By itself, a span is scored in the field that it is in.
    while let Part::As(_, inner) = part {
        part = *inner;
    }
    let path = field_of(&part).unwrap_or_default().to_owned();
    // Its lengths weigh the spans, so one that the user must not see finds nothing.
    let mapped = path.strip_suffix(STARTS).unwrap_or(&path);
    if fields::lookup(ctx.mappings, mapped).is_none() {
        return Ok(Box::new(EmptyQuery));
    }
    Ok(spans::of_part(ctx, &path, part, query.boost))
}

/// The field that `part` is scored in.
fn field_of(part: &Part<Placed>) -> Option<&str> {
    match part {
        Part::Word(word) => Some(&word.path),
        Part::As(field, _) => Some(field),
        Part::Gap(_) => None,
        Part::Near { parts, .. } | Part::Any(parts) => parts.iter().find_map(field_of),
        Part::Not(parts, ..) | Part::Containing(parts) | Part::Within(parts) => {
            parts.iter().find_map(field_of)
        }
        Part::First(part, _) => field_of(part),
    }
}

/// `rule` with the terms to look for; `None` for a gap by itself, which is nowhere.
fn part(ctx: &Context<'_>, rule: &Rule) -> Result<Option<Part<Placed>>, IndexError> {
    const APART: &str = "Clauses must have same field.";
    let failed = |why: &str| uncreated::refused(ctx, why);
    // Only a clause of `span_near` is a gap.
    let one = |rule: &Rule| Ok::<_, IndexError>(part(ctx, rule)?.unwrap_or(Part::Any(Vec::new())));
    let two = |rules: &[Rule; 2], why: &str| {
        let parts = Box::new([one(&rules[0])?, one(&rules[1])?]);
        if rules[0].field() == rules[1].field() {
            Ok(parts)
        } else {
            Err(failed(why))
        }
    };
    Ok(Some(match rule {
        Rule::Term { field, value } => term(ctx, field, value)?,
        Rule::Like(asked) => like(ctx, asked)?,
        Rule::Gap { .. } => return Ok(None),
        Rule::Near { clauses, .. } if clauses.len() == 1 => return part(ctx, &clauses[0]),
        Rule::Near {
            clauses,
            slop,
            in_order,
        } => Part::Near {
            parts: near(ctx, clauses, rule.field(), *in_order)?,
            slop: *slop,
            in_order: *in_order,
        },
        Rule::Or(rules) => {
            let parts = rules.iter().map(one).collect::<Result<_, _>>()?;
            if rules.iter().any(|other| other.field() != rule.field()) {
                return Err(failed(APART));
            }
            Part::Any(parts)
        }
        Rule::Not { rules, pre, post } => Part::Not(two(rules, APART)?, *pre, *post),
        Rule::First { rule, end } => Part::First(Box::new(one(rule)?), *end),
        Rule::Containing(rules) => Part::Containing(two(rules, "big and little not same field")?),
        Rule::Within(rules) => Part::Within(two(rules, "big and little not same field")?),
        Rule::Mask { rule, field } => Part::As(field.clone(), Box::new(one(rule)?)),
    }))
}

/// The clauses of a `span_near` in `field`.
fn near(
    ctx: &Context<'_>,
    clauses: &[Rule],
    field: &str,
    in_order: bool,
) -> Result<Vec<Part<Placed>>, IndexError> {
    let failed = |why: &str| uncreated::refused(ctx, why);
    let mut parts = Vec::with_capacity(clauses.len());
    for clause in clauses {
        let is_in_field = clause.field() == field;
        if let Rule::Gap { width, .. } = clause {
            if !is_in_field {
                return Err(failed("[span_near] clauses must have same field"));
            }
            if !in_order {
                return Err(failed("Gaps can only be added to ordered near queries"));
            }
            parts.push(Part::Gap(*width));
            continue;
        }
        parts.extend(part(ctx, clause)?);
        if !is_in_field {
            let shown = shown::rule(ctx.mappings, clause);
            return Err(failed(&format!(
                "Cannot add clause {shown} to SpanNearQuery for field {field}"
            )));
        }
    }
    Ok(parts)
}

fn term(ctx: &Context<'_>, path: &str, value: &Value) -> Result<Part<Placed>, IndexError> {
    let no_term = |kind: &str| {
        let why =
            format!("Cannot extract a term from a query on [{path}] which is of type [{kind}]");
        Err(uncreated::refused(ctx, why))
    };
    if fields::is_metadata(path) {
        return no_term(path);
    }
    match searched(ctx, path)? {
        None if derived::is_one(ctx.mappings, path) => {
            Err(derived::query::no_word(ctx, path, value)?)
        }
        // Not even looked for: the field may be one that the user must not see.
        None | Some(FieldType::Object(_)) => Ok(Part::Any(Vec::new())),
        Some(FieldType::Text(_)) => {
            let word = text(value);
            check_places(ctx, path, &text_term(ctx, path, &word), &word)?;
            Ok(spans::word(ctx, path, &word))
        }
        Some(field @ FieldType::Keyword) => {
            let kind = ctx.mappings.type_name(path, field);
            if kind != field.name() {
                return no_term(kind);
            }
            let word = ctx.mappings.normalize(path, text(value));
            check_places(ctx, path, &keyword_term(ctx, path, &word), &word)?;
            Ok(Part::Any(Vec::new()))
        }
        Some(field) => {
            // A value that the field does not take is refused first.
            compile::term(ctx, path, value, 1.0)?;
            no_term(field.name())
        }
    }
}

/// The words of `asked`, any of them.
fn like(ctx: &Context<'_>, asked: &Like) -> Result<Part<Placed>, IndexError> {
    let path = asked.field();
    if let Some((starts, start)) = asked.kept_start(ctx.mappings) {
        let start = spans::word(ctx, &starts, start);
        return Ok(Part::As(path.to_owned(), Box::new(start)));
    }
    let words = words::of(ctx, asked)?;
    if let Some(first) = words.first() {
        let is_text = matches!(fields::lookup(ctx.mappings, path), Some(FieldType::Text(_)));
        let term = if is_text {
            text_term(ctx, path, first)
        } else {
            keyword_term(ctx, path, first)
        };
        check_places(ctx, path, &term, first)?;
    }
    if let [only] = words.as_slice() {
        return Ok(spans::word(ctx, path, only));
    }
    let words = words.iter().map(|word| spans::word(ctx, path, word));
    Ok(Part::Any(words.collect()))
}

/// Refuses the word `shown` of a field that does not keep where its words are. As in OpenSearch, only when it is there.
fn check_places(ctx: &Context<'_>, path: &str, term: &Term, shown: &str) -> Result<(), IndexError> {
    if has_places(ctx.mappings, path) || doc_freq(ctx, term) == 0 {
        return Ok(());
    }
    Err(IndexError::of(
        ErrorKind::IllegalStateException,
        format!(
            "field \"{path}\" was indexed without position data; cannot run SpanTermQuery (term={shown})"
        ),
    ))
}
