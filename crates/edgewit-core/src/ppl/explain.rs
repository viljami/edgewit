//! What Edgewit does to answer a PPL query (ADR 0402): the search that takes the first commands, then a step for each of the
//! rest, in the shape of [`crate::sql::explain`].

use std::iter::Peekable;

use serde_json::{Map, Value, json};

use super::{
    command::{Action, Command, Fill, Learn},
    plan::Plan,
    table::Table,
};
use crate::{
    mapping::Mappings,
    sql::{
        SqlError,
        explain::{Step, aggregates, below, listed},
        expression::{Context, Dialect},
        grouped::Grouping,
    },
};

/// The steps of the query that `plan` is of, on an index with `mappings`.
///
/// # Errors
///
/// Those of running it, but for its values.
pub fn steps(plan: &Plan, mappings: &Mappings) -> Result<Vec<Step>, SqlError> {
    let Plan { select, rest } = plan;
    let table = if select.is_grouped() {
        Table::of_groups(
            Grouping::of_index(select, mappings, Dialect::Ppl)?.columns,
            Vec::new(),
        )
    } else {
        Table::of_sources(mappings, &[])
    };
    over(
        table,
        rest,
        below(select, mappings, &Context::new(Dialect::Ppl))?,
    )
}

/// The steps of `rest` on a `table` whose rows the steps `below` find.
///
/// # Errors
///
/// Those of running the commands, but for their values.
pub fn over(table: Table, rest: &[Command], below: Vec<Step>) -> Result<Vec<Step>, SqlError> {
    let shown = table.apply(rest)?.columns.into_iter();
    let shown: Vec<String> = shown.map(|column| column.name).collect();
    // The columns that the last command keeps are those of the answer.
    let rest = match rest.split_last() {
        Some((Command::Fields { exclude: false, .. }, before)) => before,
        _ => rest,
    };
    let mut commands = rest.iter().peekable();
    let mut above = Vec::new();
    while let Some(command) = commands.next() {
        above.extend(step(command, &mut commands));
    }
    let mut steps = vec![Step::project(&shown)];
    steps.extend(above.into_iter().rev());
    steps.extend(below);
    Ok(steps)
}

/// The step that asks a Prometheus server: with `request`, or for its metrics.
#[must_use]
pub fn scan(request: Option<String>) -> Vec<Step> {
    let (name, request) = match request {
        Some(request) => ("PrometheusMetricScan", request),
        None => (
            "PrometheusSystemTableScan",
            "PrometheusListMetricsRequest".to_owned(),
        ),
    };
    vec![Step::new(name, json!({ "request": request }))]
}

/// The step of `command`; a `sort` takes the `head` right after it.
fn step<'a>(
    command: &Command,
    next: &mut Peekable<impl Iterator<Item = &'a Command>>,
) -> Option<Step> {
    Some(match command {
        Command::Where(condition) => Step::filter(condition),
        Command::Fields {
            exclude: true,
            names,
        } => Step::new("RemoveOperator", json!({"removeList": listed(names)})),
        Command::Fields { names, .. } => Step::project(names),
        Command::Sort(order) => {
            let (mut limit, mut offset) = (None, 0);
            if let Some(Command::Head { count, from }) =
                next.next_if(|next| matches!(next, Command::Head { .. }))
            {
                (limit, offset) = (Some(*count), *from);
            }
            return Step::ordered(order, limit, offset);
        }
        Command::Head { count, from } => return Step::ordered(&[], Some(*count), *from),
        Command::Rename(names) => {
            let names = names
                .iter()
                .map(|(from, to)| (from.clone(), to.clone().into()));
            let mapping: Map<String, Value> = names.collect();
            Step::new("RenameOperator", json!({ "mapping": mapping }))
        }
        Command::Stats(stats) => Step::groups(&aggregates(&stats.columns), &stats.group),
        Command::Eval(fields) => {
            let fields = fields.iter();
            let expressions: Map<String, Value> = fields
                .map(|(name, expr)| (name.clone(), expr.to_string().into()))
                .collect();
            Step::new(
                "OpenSearchEvalOperator",
                json!({ "expressions": expressions }),
            )
        }
        Command::Dedup {
            count,
            fields,
            keepempty,
            consecutive,
        } => Step::new(
            "DedupeOperator",
            json!({"dedupeList": listed(fields), "allowedDuplication": count, "keepEmpty": keepempty,
                   "consecutive": consecutive}),
        ),
        Command::Top {
            rare,
            count,
            fields,
            by,
        } => Step::new(
            "RareTopNOperator",
            json!({"commandType": if *rare { "RARE" } else { "TOP" }, "noOfResults": count,
                   "fields": listed(fields), "groupBy": listed(by)}),
        ),
        other => return of_rows(other),
    })
}

/// The step of a command that OpenSearch has only with Calcite, whose plans look otherwise.
fn of_rows(command: &Command) -> Option<Step> {
    Some(match command {
        Command::Reverse => Step::new("ReverseOperator", json!({})),
        Command::Eventstats(stats) => {
            let groups: Vec<String> = stats.group.iter().map(ToString::to_string).collect();
            Step::new(
                "WindowOperator",
                json!({"function": aggregates(&stats.columns), "partitionBy": listed(&groups)}),
            )
        }
        Command::Streamstats(stream) => {
            let groups: Vec<String> = stream
                .select
                .group
                .iter()
                .map(ToString::to_string)
                .collect();
            Step::new(
                "WindowOperator",
                json!({"function": aggregates(&stream.select.columns), "partitionBy": listed(&groups),
                       "window": stream.frame.window, "current": stream.frame.is_current}),
            )
        }
        Command::Bin(bin) => Step::new(
            "BinOperator",
            json!({"field": bin.field, "alias": bin.name, "width": bin.width.to_string()}),
        ),
        Command::Pivot(pivot) => Step::new(
            "ChartOperator",
            json!({"limit": pivot.split.as_ref().map(|split| split.limit),
                   "other": pivot.split.as_ref().map(|split| split.other.clone())}),
        ),
        Command::Expand { field, name, .. } => {
            Step::new("ExpandOperator", json!({"field": field, "alias": name}))
        }
        Command::Learn(learn) => of_learning(learn),
        Command::Combine(field) => Step::new("CombineOperator", json!({ "field": field })),
        Command::Lines(field) => Step::new("LinesOperator", json!({ "field": field })),
        Command::Regex {
            field,
            pattern,
            is_kept,
        } => Step::new(
            "RegexOperator",
            json!({"field": field, "pattern": pattern, "negated": !is_kept}),
        ),
        Command::Parse {
            source,
            pattern,
            is_grok,
        } => Step::new(
            "ParseOperator",
            json!({"method": if *is_grok { "grok" } else { "regex" }, "field": source.to_string(), "pattern": pattern}),
        ),
        Command::Rex(rex) => Step::new(
            "RexOperator",
            json!({"mode": if rex.is_sed { "sed" } else { "extract" }, "field": rex.field, "pattern": rex.pattern}),
        ),
        Command::Replace { pairs, fields } => {
            let pairs: Map<String, Value> = pairs
                .iter()
                .map(|(from, to)| (from.clone(), to.clone().into()))
                .collect();
            Step::new(
                "ReplaceOperator",
                json!({"replacements": pairs, "fields": listed(fields)}),
            )
        }
        Command::Fillnull(Fill::All(value)) => {
            Step::new("FillNullOperator", json!({"value": value.to_string()}))
        }
        Command::Fillnull(Fill::Each(each)) => {
            let values: Map<String, Value> = each
                .iter()
                .map(|(field, value)| (field.clone(), value.to_string().into()))
                .collect();
            Step::new("FillNullOperator", json!({ "values": values }))
        }
        Command::Trendline { trends, .. } => {
            let computations: Vec<Value> = trends
                .iter()
                .map(|trend| {
                    json!({"computationType": if trend.is_weighted { "wma" } else { "sma" },
                           "numberOfDataPoints": trend.points, "dataField": trend.field, "alias": trend.name})
                })
                .collect();
            Step::new("TrendlineOperator", json!({ "computations": computations }))
        }
        Command::Totals(totals) => Step::new(
            "TotalsOperator",
            json!({"row": totals.row, "column": totals.column, "fields": listed(&totals.fields)}),
        ),
        Command::Flatten { field, .. } => Step::new("FlattenOperator", json!({ "field": field })),
        Command::Transpose { rows, column } => Step::new(
            "TransposeOperator",
            json!({"rows": rows, "columnName": column}),
        ),
        _ => return None,
    })
}

fn of_learning(learn: &Learn) -> Step {
    let action = match &learn.action {
        Action::Both => "trainandpredict",
        Action::Train { .. } => "train",
        Action::Predict(_) => "predict",
    };
    Step::new(
        "LearnOperator",
        json!({"action": action, "algorithm": learn.algorithm.name(), "arguments": learn.given,
               "categoryField": learn.category}),
    )
}

#[cfg(test)]
mod tests;
