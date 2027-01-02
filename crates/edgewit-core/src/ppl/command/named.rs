//! What a command reads besides the rows (ADR 0409): other searches, and fields by names with the index or the alias
//! before them (`l.a`).

use super::{Command, Fill, Foreach, Over, Start};
use crate::{
    ppl::parser::Query,
    sql::{
        expression::Expr,
        parser::{Column, Columns, Expression, Item, Order, Select},
    },
};

/// The name that a field has among the rows, `None` where it is the one given.
pub type Known<'a> = &'a dyn Fn(&str) -> Option<String>;

fn put(name: &mut String, known: Known) {
    if let Some(other) = known(name) {
        *name = other;
    }
}

/// `expr` with each field under the name that it is known by.
#[must_use]
pub fn renamed(expr: &Expr, known: Known) -> Expr {
    expr.replaced(&|part| match part {
        Expr::Field(name) => known(name).map(Expr::Field),
        _ => None,
    })
}

fn order(order: &mut Order, known: Known) {
    put(&mut order.field, known);
    order.expr = renamed(&order.expr, known);
}

/// `select` with what `each` makes of its expressions, whose columns are still called as written.
pub(super) fn select(select: &mut Select, each: &dyn Fn(&Expr) -> Expr) {
    if let Columns::Named(columns) = &mut select.columns {
        for column in columns {
            let expr = column.item.expr();
            let read = each(&expr);
            if read != expr {
                let name = column.item.name().to_owned();
                *column = Column {
                    item: Item::Expression(Expression { expr: read, name }),
                    alias: column.alias.take(),
                };
            }
        }
    }
    for expr in select.group.iter_mut().chain(&mut select.having) {
        *expr = each(expr);
    }
}

impl Command {
    /// The searches that the command reads, without those of an `appendpipe`.
    #[must_use]
    pub fn searches(&self) -> Vec<&Query> {
        match self {
            Self::Append(search) => search.iter().map(AsRef::as_ref).collect(),
            Self::AppendColumns { search, .. } => vec![search],
            Self::Multisearch(searches) | Self::Union { searches, .. } => searches.iter().collect(),
            Self::Join(join) => vec![&join.search],
            Self::Lookup(lookup) => vec![&lookup.search],
            Self::Graph(graph) => vec![&graph.search],
            _ => Vec::new(),
        }
    }

    /// The command with each field that it reads under the name that it is `known` by.
    #[must_use]
    pub fn known(mut self, known: Known) -> Self {
        let mut names: Vec<&mut String> = Vec::new();
        let read = |expr: &Expr| renamed(expr, known);
        match &mut self {
            Self::Where(expr)
            | Self::Parse { source: expr, .. }
            | Self::Fillnull(Fill::All(expr)) => *expr = renamed(expr, known),
            Self::Sort(by) => by.iter_mut().for_each(|by| order(by, known)),
            Self::Stats(stats) | Self::Eventstats(stats) => select(stats, &read),
            Self::Streamstats(stream) => {
                select(&mut stream.select, &read);
                for condition in stream.before.iter_mut().chain(&mut stream.after) {
                    *condition = renamed(condition, known);
                }
            }
            Self::Bin(bin) => {
                // Without a name of its own, the range has the field's.
                if bin.name == bin.field {
                    names.push(&mut bin.name);
                }
                names.push(&mut bin.field);
            }
            Self::Expand { field, name, .. } => {
                if name == field {
                    names.push(name);
                }
                names.push(field);
            }
            Self::Convert(convert) => {
                for conversion in &mut convert.each {
                    // Without a name of its own, the value takes the field's place.
                    names.push(&mut conversion.field);
                }
            }
            Self::Patterns(patterns) => {
                patterns.field = renamed(&patterns.field, known);
                names.extend(&mut patterns.by);
            }
            Self::Graph(graph) => {
                if let Start::Field(field) = &mut graph.start {
                    names.push(field);
                }
            }
            Self::Learn(learn) => names.extend(&mut learn.category),
            Self::Foreach(foreach) => names.extend(each(foreach, known)),
            Self::Series(series) => {
                names.extend([&mut series.row, &mut series.column]);
                names.extend(&mut series.values);
            }
            Self::Eval(fields) => {
                for (_, expr) in fields {
                    *expr = renamed(expr, known);
                }
            }
            Self::Fillnull(Fill::Each(fields)) => {
                for (name, expr) in fields {
                    put(name, known);
                    *expr = renamed(expr, known);
                }
            }
            Self::Trendline { sort, trends } => {
                if let Some(by) = sort {
                    order(by, known);
                }
                names.extend(trends.iter_mut().map(|trend| &mut trend.field));
            }
            Self::Fields { names: fields, .. }
            | Self::Dedup { fields, .. }
            | Self::Replace { fields, .. } => names.extend(fields),
            Self::Totals(totals) => names.extend(&mut totals.fields),
            Self::Top { fields, by, .. } => names.extend(fields.iter_mut().chain(by)),
            Self::Rename(pairs) => names.extend(pairs.iter_mut().map(|(from, _)| from)),
            Self::Spath { input: field, .. }
            | Self::Regex { field, .. }
            | Self::Flatten { field, .. }
            | Self::Combine(field)
            | Self::Lines(field) => names.push(field),
            Self::Rex(rex) => names.push(&mut rex.field),
            Self::Lookup(lookup) => {
                names.extend(lookup.keys.iter_mut().map(|(_, beside)| beside));
            }
            Self::Make(_)
            | Self::Describe(_)
            | Self::Rest(_)
            | Self::Sources
            | Self::Outside(_)
            | Self::Timewrap(_)
            | Self::Reverse
            | Self::Head { .. }
            | Self::Transpose { .. }
            | Self::Pivot(_)
            | Self::Append(_)
            | Self::AppendColumns { .. }
            | Self::AppendPipe(_)
            | Self::Multisearch(_)
            | Self::Union { .. }
            | Self::Join(_) => {}
        }
        for name in names {
            put(name, known);
        }
        self
    }
}

/// Renames in the expressions of `foreach`; the fields that it names itself are still to do.
fn each<'a>(foreach: &'a mut Foreach, known: Known) -> &'a mut [String] {
    for (_, expr) in &mut foreach.eval {
        *expr = renamed(expr, known);
    }
    match &mut foreach.over {
        Over::Fields(fields) => fields,
        Over::List(expr) | Over::Json(expr) | Over::Any(Some(expr)) => {
            *expr = renamed(expr, known);
            &mut []
        }
        Over::Any(None) => &mut [],
    }
}

#[cfg(test)]
mod tests;
