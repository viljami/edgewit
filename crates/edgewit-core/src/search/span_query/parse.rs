//! The `span_*` queries as a request gives them.

use super::{Like, Rule, SpanQuery};
use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node, Pos},
    search::{
        describe::java_float,
        full_text::flag,
        query::{self, Query, unsupported},
    },
};

/// Parses the query `name`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for a parameter that a query does not have or cannot do without, for a clause that is
/// no span query, and for one with a boost of its own.
pub fn parse(name: &str, body: &Node) -> Result<Query, IndexError> {
    let (rule, boost) = match name {
        "span_term" => term(body)?,
        "span_multi" => multi(body)?,
        "span_near" => near(body)?,
        "span_or" => or(body)?,
        "span_not" => not(body)?,
        "span_first" => first(body)?,
        "span_containing" | "span_within" => two(name, body)?,
        "span_gap" => {
            let why = "[span_gap] can only be a clause of [span_near]";
            return Err(IndexError::parsing(why, body.pos));
        }
        // By either of its names.
        _ => mask(body)?,
    };
    Ok(Query::Span(SpanQuery { rule, boost }))
}

type Parsed = Result<(Rule, f32), IndexError>;

/// Whether `node` is a number, a text or a flag.
fn is_scalar(node: &Node) -> bool {
    matches!(node.kind, Kind::Number(_) | Kind::String(_) | Kind::Bool(_))
}

/// A whole number, or a text of one. As in OpenSearch, a fraction loses what is after the point.
fn whole(node: &Node) -> Result<i32, IndexError> {
    let text = node.as_text();
    let number = text.trim().parse::<f64>().ok();
    let number = number.filter(|number| number.is_finite());
    let cut = number.and_then(|number| format!("{:.0}", number.trunc()).parse().ok());
    cut.ok_or_else(|| IndexError::number_format(&text))
}

/// A clause of the query that `owner` tells of, such as `span_near [clauses]`.
fn span(owner: &str, node: &Node) -> Result<Rule, IndexError> {
    match query::parse(node)? {
        Query::Span(query) => {
            check_boost(owner, query.boost, node.pos)?;
            Ok(query.rule)
        }
        _ => Err(IndexError::parsing(
            format!("{owner} must be of type span query"),
            node.end,
        )),
    }
}

/// A clause may not have a boost of its own.
fn check_boost(owner: &str, boost: f32, pos: Pos) -> Result<(), IndexError> {
    if boost.to_bits() == 1.0_f32.to_bits() {
        return Ok(());
    }
    let what = format!(
        "{owner} as a nested span clause can't have non-default boost value [{}]",
        java_float(boost)
    );
    Err(IndexError::parsing(what, pos))
}

/// The parameters of the query `name` that `read` does not take, of which `boost` and `_name` go with every query.
fn each<'a>(
    name: &str,
    body: &'a Node,
    mut read: impl FnMut(&'a Field) -> Result<bool, IndexError>,
) -> Result<f32, IndexError> {
    let mut boost = 1.0;
    for param in query::object(name, body)? {
        if read(param)? {
            continue;
        }
        match param.name.as_str() {
            "boost" if is_scalar(&param.value) => boost = query::boost(name, &param.value)?,
            "_name" if is_scalar(&param.value) => {}
            _ => return Err(unsupported(name, param)),
        }
    }
    Ok(boost)
}

fn term(body: &Node) -> Parsed {
    const NAME: &str = "span_term";
    query::no_list(NAME, body)?;
    let field = query::single_field(NAME, body)?;
    let mut value = None;
    let mut boost = 1.0;
    if field.value.fields().is_some() {
        boost = each(NAME, &field.value, |param| {
            let is_value = matches!(param.name.as_str(), "value" | "term");
            if is_value && is_scalar(&param.value) {
                value = Some(param.value.to_value());
            }
            Ok(is_value && (is_scalar(&param.value) || matches!(param.value.kind, Kind::Null)))
        })?;
    } else if is_scalar(&field.value) {
        value = Some(field.value.to_value());
    }
    let value = value.ok_or_else(|| IndexError::illegal_argument("value cannot be null"))?;
    let field = field.name.clone();
    Ok((Rule::Term { field, value }, boost))
}

fn multi(body: &Node) -> Parsed {
    const NAME: &str = "span_multi";
    let mut like = None;
    let boost = each(NAME, body, |param| {
        if param.name != "match" || param.value.fields().is_none() {
            return Ok(false);
        }
        let found = Like::of(query::parse(&param.value)?);
        like = Some(found.ok_or_else(|| {
            let what = format!("[{NAME}] [match] must be of type multi term query");
            IndexError::parsing(what, param.value.end)
        })?);
        Ok(true)
    })?;
    let missing = || {
        let what = format!("[{NAME}] must have [match] multi term query clause");
        IndexError::parsing(what, body.end)
    };
    Ok((Rule::Like(like.ok_or_else(missing)?), boost))
}

/// The clauses of `span_near` or `span_or`, of which there must be one.
fn clauses(
    name: &str,
    param: &Field,
    read: impl Fn(&str, &Node) -> Result<Rule, IndexError>,
) -> Result<Option<Vec<Rule>>, IndexError> {
    let ("clauses", Kind::Array(nodes)) = (param.name.as_str(), &param.value.kind) else {
        return Ok(None);
    };
    let owner = format!("{name} [clauses]");
    nodes
        .iter()
        .map(|node| read(&owner, node))
        .collect::<Result<_, _>>()
        .map(Some)
}

fn some(name: &str, found: Vec<Rule>, body: &Node) -> Result<Vec<Rule>, IndexError> {
    if found.is_empty() {
        let what = format!("{name} must include [clauses]");
        return Err(IndexError::parsing(what, body.end));
    }
    Ok(found)
}

fn near(body: &Node) -> Parsed {
    const NAME: &str = "span_near";
    let (mut found, mut slop, mut in_order) = (Vec::new(), 0, true);
    let boost = each(NAME, body, |param| {
        if let Some(rules) = clauses(NAME, param, near_clause)? {
            found.extend(rules);
            return Ok(true);
        }
        match param.name.as_str() {
            _ if !is_scalar(&param.value) => return Ok(false),
            "slop" => slop = whole(&param.value)?,
            "in_order" => in_order = flag(&param.value)?,
            _ => return Ok(false),
        }
        Ok(true)
    })?;
    let clauses = some(NAME, found, body)?;
    let rule = Rule::Near {
        clauses,
        slop,
        in_order,
    };
    Ok((rule, boost))
}

/// A clause of `span_near`, which may also be a `span_gap`.
fn near_clause(owner: &str, node: &Node) -> Result<Rule, IndexError> {
    const GAP: &str = "span_gap";
    match node.fields() {
        Some([only]) if only.name == GAP => {
            let fields = query::object(GAP, &only.value)?;
            if fields.is_empty() {
                let what = format!("[{GAP}] field name is null or empty");
                return Err(IndexError::illegal_argument(what));
            }
            let field = query::single_field(GAP, &only.value)?;
            Ok(Rule::Gap {
                field: field.name.clone(),
                width: whole(&field.value)?,
            })
        }
        _ => span(owner, node),
    }
}

fn or(body: &Node) -> Parsed {
    const NAME: &str = "span_or";
    let mut found = Vec::new();
    let boost = each(NAME, body, |param| {
        let rules = clauses(NAME, param, span)?;
        let is_read = rules.is_some();
        found.extend(rules.into_iter().flatten());
        Ok(is_read)
    })?;
    Ok((Rule::Or(some(NAME, found, body)?), boost))
}

/// Reads `param` when it is the clause `wanted` of the query `name`.
fn part(
    name: &str,
    wanted: &str,
    param: &Field,
    into: &mut Option<Rule>,
) -> Result<bool, IndexError> {
    let is_it = param.name == wanted && param.value.fields().is_some();
    if is_it {
        *into = Some(span(&format!("{name} [{wanted}]"), &param.value)?);
    }
    Ok(is_it)
}

fn not(body: &Node) -> Parsed {
    const NAME: &str = "span_not";
    let (mut include, mut exclude) = (None, None);
    let (mut dist, mut pre, mut post) = (None, None, None);
    let boost = each(NAME, body, |param| {
        if part(NAME, "include", param, &mut include)?
            || part(NAME, "exclude", param, &mut exclude)?
        {
            return Ok(true);
        }
        let number = match param.name.as_str() {
            _ if !is_scalar(&param.value) => return Ok(false),
            "dist" => &mut dist,
            "pre" => &mut pre,
            "post" => &mut post,
            _ => return Ok(false),
        };
        *number = Some(whole(&param.value)?);
        Ok(true)
    })?;
    let without = |clause: &str| {
        let what = format!("{NAME} must have [{clause}] span query clause");
        IndexError::parsing(what, body.end)
    };
    let include = include.ok_or_else(|| without("include"))?;
    let exclude = exclude.ok_or_else(|| without("exclude"))?;
    if dist.is_some() && (pre.is_some() || post.is_some()) {
        let what = format!("{NAME} can either use [dist] or [pre] & [post] (or none)");
        return Err(IndexError::parsing(what, body.pos));
    }
    let rule = Rule::Not {
        rules: Box::new([include, exclude]),
        pre: pre.or(dist).unwrap_or(0).max(0),
        post: post.or(dist).unwrap_or(0).max(0),
    };
    Ok((rule, boost))
}

fn first(body: &Node) -> Parsed {
    const NAME: &str = "span_first";
    let (mut rule, mut end) = (None, None);
    let boost = each(NAME, body, |param| {
        if part(NAME, "match", param, &mut rule)? {
            return Ok(true);
        }
        let is_end = param.name == "end" && is_scalar(&param.value);
        if is_end {
            end = Some(whole(&param.value)?);
        }
        Ok(is_end)
    })?;
    let without = |what: &str| IndexError::parsing(format!("{NAME} must have {what}"), body.end);
    let rule = Box::new(rule.ok_or_else(|| without("[match] span query clause"))?);
    let end = end.ok_or_else(|| without("[end] set for it"))?;
    if end < 0 {
        let why = "parameter [end] needs to be positive.";
        return Err(IndexError::illegal_argument(why));
    }
    Ok((Rule::First { rule, end }, boost))
}

/// `span_containing` and `span_within`.
fn two(name: &str, body: &Node) -> Parsed {
    let (mut big, mut little) = (None, None);
    let boost = each(name, body, |param| {
        Ok(part(name, "big", param, &mut big)? || part(name, "little", param, &mut little)?)
    })?;
    let without = |clause: &str| {
        if name == "span_within" {
            return IndexError::parsing(format!("{name} must include [{clause}]"), body.end);
        }
        IndexError::illegal_argument(format!("inner clause [{clause}] cannot be null."))
    };
    let big = big.ok_or_else(|| without("big"))?;
    let little = little.ok_or_else(|| without("little"))?;
    let rules = Box::new([big, little]);
    let rule = if name == "span_within" {
        Rule::Within(rules)
    } else {
        Rule::Containing(rules)
    };
    Ok((rule, boost))
}

fn mask(body: &Node) -> Parsed {
    const NAME: &str = "span_field_masking";
    let (mut rule, mut field) = (None, None);
    let boost = each(NAME, body, |param| {
        match param.name.as_str() {
            "query" if param.value.fields().is_some() => {
                let Query::Span(query) = query::parse(&param.value)? else {
                    let what = format!("[{NAME}] query must be of type span query");
                    return Err(IndexError::parsing(what, param.value.pos));
                };
                check_boost(&format!("{NAME} [query]"), query.boost, param.value.pos)?;
                rule = Some(Box::new(query.rule));
            }
            "field" if is_scalar(&param.value) => field = Some(param.value.as_text()),
            _ => return Ok(false),
        }
        Ok(true)
    })?;
    let without = |what: &str| IndexError::parsing(format!("{NAME} must have {what}"), body.end);
    let rule = rule.ok_or_else(|| without("[query] span query clause"))?;
    let field = field.ok_or_else(|| without("[field] set for it"))?;
    Ok((Rule::Mask { rule, field }, boost))
}
