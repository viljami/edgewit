//! A `SELECT` as the search it runs (ADR 0046, ADR 0238): its condition as a query, its order as a sort, `LIMIT` and
//! `OFFSET` as `size` and `from`, as the SQL plugin pushes them down to OpenSearch. Where a part of the condition or of
//! the order is computed on each hit, the search goes through the hits ([`super::scan`]).

use serde_json::{Map, Value, json};

use super::{
    SqlError,
    expression::{Context, Dialect, Expr},
    filter::filter,
    parser::{Columns, Select},
    rows::{self, Computed},
};
use crate::{
    fields,
    mapping::{FieldType, Mappings},
};

/// The most rows a statement answers: OpenSearch's result window.
pub const MAX_ROWS: u64 = 10_000;

/// How a statement without groups gets its hits.
#[derive(Debug, Clone, PartialEq)]
pub struct Search {
    /// The search. It has no `from` and no `size` where the hits are gone through.
    pub body: Value,
    /// What a hit must meet besides.
    pub rest: Vec<Computed>,
    /// What the hits are sorted by; empty where the search sorts them.
    pub order: Vec<Key>,
}

/// A value that hits are sorted by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    pub value: Computed,
    pub ascending: bool,
    pub nulls_first: bool,
}

impl Search {
    /// Whether the search itself answers the statement: nothing is left to compute before its rows are known.
    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.rest.is_empty() && self.order.is_empty()
    }
}

/// The search of `select` on an index with `mappings`, its constants as `context` has them.
///
/// # Errors
///
/// A field the index does not have, an order by a `text` field without a `keyword` multi-field, and a function or an
/// operator given what it does not take.
pub fn search(select: &Select, mappings: &Mappings, context: &Context) -> Result<Search, SqlError> {
    let filter = filter(select.filter.as_ref(), mappings, context)?;
    let mut search = Search {
        body: json!({"query": filter.query}),
        rest: filter.rest,
        order: Vec::new(),
    };
    let mut sort = Vec::new();
    for order in &select.order {
        if let Expr::Field(field) = &order.expr {
            if field == rows::SCORE {
                let direction = if order.ascending { "asc" } else { "desc" };
                sort.push(json!({rows::SCORE: {"order": direction}}));
                continue;
            }
            let missing = if order.nulls_first { "_first" } else { "_last" };
            let direction = if order.ascending { "asc" } else { "desc" };
            sort.push(json!({sorted(field, mappings)?: {"order": direction, "missing": missing}}));
        }
    }
    if sort.len() < select.order.len() {
        for order in &select.order {
            search.order.push(Key {
                value: Computed::new(&order.expr, mappings, context.dialect)?,
                ascending: order.ascending,
                nulls_first: order.nulls_first,
            });
        }
    } else if !sort.is_empty() {
        search.body["sort"] = sort.into();
    }
    if let Some(fields) = highlighted(&select.columns) {
        search.body["highlight"] = json!({"fields": fields});
    }
    if let Some(sort) = by_text(select, &mut search, context) {
        search.body["sort"] = sort;
    }
    if search.is_whole() {
        let room = MAX_ROWS.saturating_sub(select.offset);
        search.body["from"] = select.offset.into();
        search.body["size"] = select.limit.map_or(room, |limit| limit.min(room)).into();
    }
    Ok(search)
}

/// What `columns` highlight, by field.
fn highlighted(columns: &Columns) -> Option<Map<String, Value>> {
    let Columns::Named(columns) = columns else {
        return None;
    };
    let mut fields = Map::new();
    for column in columns {
        let expr = column.item.expr();
        let mut calls = Vec::new();
        expr.highlights(&mut calls);
        for call in calls {
            call.request(&mut fields);
        }
    }
    (!fields.is_empty()).then_some(fields)
}

/// The sort of a statement that has no order of its own but has a full-text function or reads the score. PPL's rows come by
/// their scores. SQL's come as the documents do, or by their scores where there is a `LIMIT`, and have a score only where
/// `score` or the order asks for it.
fn by_text(select: &Select, search: &mut Search, context: &Context) -> Option<Value> {
    let mut calls = Vec::new();
    if let Some(filter) = &select.filter {
        filter.full_texts(&mut calls);
    }
    if context.dialect == Dialect::Ppl {
        let is_free = search.order.is_empty() && search.body.get("sort").is_none();
        return (is_free && !calls.is_empty()).then(|| json!([rows::SCORE]));
    }
    let reads = |exprs: &mut dyn Iterator<Item = Expr>| {
        let mut names = Vec::new();
        exprs.for_each(|expr| expr.fields(&mut names));
        names.iter().any(|name| name == rows::SCORE)
    };
    let is_scored = calls.iter().any(|call| call.weight.is_some())
        || reads(&mut select.order.iter().map(|order| order.expr.clone()));
    if is_scored {
        search.body["track_scores"] = true.into();
    }
    let is_shown = match &select.columns {
        Columns::All => false,
        Columns::Named(columns) => reads(&mut columns.iter().map(|column| column.item.expr())),
    };
    let is_free = select.order.is_empty() && select.limit.is_none();
    (is_free && (is_shown || !calls.is_empty())).then(|| json!(["_doc"]))
}

/// SQL's `LIKE` pattern as a wildcard: `%` any run, `_` one character, `\` escaping either.
pub(super) fn wildcard(pattern: &str) -> String {
    let mut out = String::new();
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        match c {
            '%' => out.push('*'),
            '_' => out.push('?'),
            '\\' => {
                if let Some(next) = chars.next() {
                    if matches!(next, '*' | '?') {
                        out.push('\\');
                    }
                    out.push(next);
                }
            }
            '*' | '?' => {
                out.push('\\');
                out.push(c);
            }
            other => out.push(other),
        }
    }
    out
}

/// The field that sorts by `field`.
fn sorted(field: &str, mappings: &Mappings) -> Result<String, SqlError> {
    let field = exact(field, mappings)?;
    if matches!(fields::lookup(mappings, &field), Some(FieldType::Text(_))) {
        return Err(SqlError::unsupported(&format!(
            "An order by the text field [{field}]"
        )));
    }
    Ok(field)
}

pub(super) fn known<'a>(field: &str, mappings: &'a Mappings) -> Result<&'a FieldType, SqlError> {
    fields::lookup(mappings, field).ok_or_else(|| SqlError::unknown_field(field))
}

/// The field an exact comparison reads: a `text` field's `keyword` multi-field when it has one, as the SQL plugin
/// compares text, else the field itself.
pub(super) fn exact(field: &str, mappings: &Mappings) -> Result<String, SqlError> {
    match known(field, mappings)? {
        FieldType::Text(text) => Ok(text
            .fields
            .iter()
            .find(|(_, kind)| matches!(kind, FieldType::Keyword))
            .map_or_else(|| field.to_owned(), |(name, _)| format!("{field}.{name}"))),
        _ => Ok(field.to_owned()),
    }
}

#[cfg(test)]
mod tests;
