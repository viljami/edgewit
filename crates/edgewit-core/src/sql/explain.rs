//! What Edgewit does to answer a statement (ADR 0402), as the tree of operators that OpenSearch's SQL plugin shows: each one
//! works on the rows of the one below it, and the lowest is the search. Nothing is searched for it.

use serde_json::{Map, Value, json};

use super::{
    SqlError,
    dsl::{self, MAX_ROWS},
    expression::{Context, Dialect, Expr, Join},
    filter::filter,
    grouped::{Grouping, hits::Hits, pushed::Pushed},
    parser::{Columns, Order, Select},
    rows::{self, Computed},
    scan::Scan,
};
use crate::mapping::Mappings;

/// One operator and what it is told, such as the conditions of a filter.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub name: &'static str,
    pub description: Value,
}

impl Step {
    #[must_use]
    pub fn new(name: &'static str, description: Value) -> Self {
        Self { name, description }
    }

    /// The columns of the answer.
    #[must_use]
    pub fn project(fields: &[String]) -> Self {
        Self::new("ProjectOperator", json!({"fields": listed(fields)}))
    }

    #[must_use]
    pub fn filter(condition: &Expr) -> Self {
        let conditions = condition.to_string();
        Self::new("FilterOperator", json!({ "conditions": conditions }))
    }

    /// Rows in an order, a number of them, or both; `None` where neither is asked for.
    #[must_use]
    pub fn ordered(order: &[Order], limit: Option<u64>, offset: u64) -> Option<Self> {
        let sorted: Map<String, Value> = order
            .iter()
            .map(|order| {
                let way = if order.ascending { "ASC" } else { "DESC" };
                let nulls = if order.nulls_first {
                    "NULL_FIRST"
                } else {
                    "NULL_LAST"
                };
                let told = json!({"sortOrder": way, "nullOrder": nulls});
                (order.expr.to_string(), told)
            })
            .collect();
        let is_cut = limit.is_some() || offset > 0;
        let limit = limit.unwrap_or(MAX_ROWS);
        match (sorted.is_empty(), is_cut) {
            (true, false) => None,
            (true, true) => Some(Self::new(
                "LimitOperator",
                json!({"limit": limit, "offset": offset}),
            )),
            (false, false) => Some(Self::new("SortOperator", json!({ "sortList": sorted }))),
            (false, true) => Some(Self::new(
                "TakeOrderedOperator",
                json!({"limit": limit, "offset": offset, "sortList": sorted}),
            )),
        }
    }

    /// The groups of rows by `keys`, with `aggregates` of each.
    #[must_use]
    pub fn groups(aggregates: &[String], keys: &[Expr]) -> Self {
        let keys: Vec<String> = keys.iter().map(ToString::to_string).collect();
        let told = json!({"aggregators": listed(aggregates), "groupBy": listed(&keys)});
        Self::new("AggregationOperator", told)
    }

    /// The search `body` on `index`.
    fn search(index: &str, body: &Value) -> Self {
        let request = format!("OpenSearchQueryRequest(indexName={index}, sourceBuilder={body})");
        Self::new("OpenSearchIndexScan", json!({ "request": request }))
    }
}

/// `[a, b]`.
#[must_use]
pub fn listed(items: &[String]) -> String {
    format!("[{}]", items.join(", "))
}

/// The answer for `steps`, the lowest one last.
#[must_use]
pub fn render(steps: Vec<Step>) -> Value {
    let root = steps
        .into_iter()
        .rev()
        .fold(None, |below: Option<Value>, step| {
            let children: Vec<Value> = below.into_iter().collect();
            Some(json!({"name": step.name, "description": step.description, "children": children}))
        });
    json!({ "root": root })
}

/// The steps of a `SELECT` of SQL on an index with `mappings`.
///
/// # Errors
///
/// Those of running it, but for its values, and a statement of several tables or with a subquery: what these read
/// depends on the rows.
pub fn select(select: &Select, mappings: &Mappings) -> Result<Vec<Step>, SqlError> {
    if !select.tables.is_empty() || !select.subqueries().is_empty() {
        return Err(SqlError::unsupported(
            "The explanation of a JOIN or a subquery",
        ));
    }
    let context = Context::new(Dialect::Sql);
    let columns = if select.is_grouped() {
        Grouping::of_index(select, mappings, Dialect::Sql)?.columns
    } else {
        rows::columns(select, mappings)?
    };
    let names: Vec<String> = columns.into_iter().map(|column| column.name).collect();
    let mut steps = vec![Step::project(&names)];
    if select.reads() {
        steps.extend(below(select, mappings, &context)?);
    } else {
        steps.push(Step::new("ValuesOperator", json!({"values": [[]]})));
    }
    Ok(steps)
}

/// The steps that find the rows of `select`, before its columns are picked.
///
/// # Errors
///
/// Those of running it, but for its values.
pub(crate) fn below(
    select: &Select,
    mappings: &Mappings,
    context: &Context,
) -> Result<Vec<Step>, SqlError> {
    if select.is_grouped() {
        return grouped(select, mappings, context);
    }
    let search = dsl::search(select, mappings, context)?;
    if search.is_whole() {
        return Ok(vec![Step::search(&select.index, &search.body)]);
    }
    let order: &[Order] = if search.order.is_empty() {
        &[]
    } else {
        &select.order
    };
    let mut steps = Vec::from_iter(Step::ordered(order, select.limit, select.offset));
    steps.extend(computed(&search.rest));
    let (_, body) = Scan::new(search, select);
    steps.push(Step::search(&select.index, &body));
    Ok(steps)
}

/// The conditions that are computed on each hit.
fn computed(rest: &[Computed]) -> Option<Step> {
    let conditions = rest.iter().map(|condition| condition.expr.clone());
    let all =
        conditions.reduce(|left, right| Expr::Join(Join::And, Box::new(left), Box::new(right)))?;
    Some(Step::filter(&all))
}

fn grouped(select: &Select, mappings: &Mappings, context: &Context) -> Result<Vec<Step>, SqlError> {
    let grouping = Grouping::of_index(select, mappings, context.dialect)?;
    let mut steps = Vec::from_iter(Step::ordered(&select.order, select.limit, select.offset));
    if select.distinct && !select.group.is_empty() {
        steps.push(Step::new(
            "DedupeOperator",
            json!({"dedupeList": listed(&names(&select.columns)), "allowedDuplication": 1, "keepEmpty": true,
                   "consecutive": false}),
        ));
    }
    steps.extend(select.having.as_ref().map(Step::filter));
    let filter = filter(select.filter.as_ref(), mappings, context)?;
    if let Some(pushed) = Pushed::new(&grouping, &filter, (mappings, context))? {
        steps.push(Step::search(&select.index, &pushed.body(None)));
        return Ok(steps);
    }
    steps.push(Step::groups(&aggregates(&select.columns), &select.group));
    steps.extend(computed(&filter.rest));
    let (_, body) = Hits::new(&grouping, filter, mappings)?;
    steps.push(Step::search(&select.index, &body));
    Ok(steps)
}

/// The names of `columns`, as the statement writes them.
fn names(columns: &Columns) -> Vec<String> {
    match columns {
        Columns::All => vec!["*".to_owned()],
        Columns::Named(columns) => columns
            .iter()
            .map(|column| column.item.name().to_owned())
            .collect(),
    }
}

/// The columns that are aggregates or computed from some, by their aliases if they have one.
#[must_use]
pub fn aggregates(columns: &Columns) -> Vec<String> {
    let Columns::Named(columns) = columns else {
        return Vec::new();
    };
    columns
        .iter()
        .filter(|column| column.item.expr().has_aggregate())
        .map(|column| column.name().to_owned())
        .collect()
}

#[cfg(test)]
mod tests;
