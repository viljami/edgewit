//! What a PPL query asks of the metrics of a Prometheus server (ADR 0513): the conditions and the `stats` right after the
//! source become a query in the language of Prometheus, and the commands after them run on the rows
//! ([`super::table`]).
//! <https://docs.opensearch.org/3.10/sql-and-ppl/ppl/admin/connectors/prometheus-connector/>

use edgewit_datasource::{
    answer::{Metric, Series},
    promql::{FUNCTIONS, Range, Selected},
};
use serde_json::{Map, Value};

use super::{command::Command, parser::Query, plan::unqualified, refused, table::Table};
use crate::{
    java_hash,
    mapping::{FieldType, Mappings},
    sql::{
        SqlError,
        expression::{Dialect, Expr, Step, Unit},
        grouped::Grouping,
        kind::Kind,
        parser::Select,
        rows::{Column, Computed, timestamp},
    },
};

mod filter;

/// The columns of every metric, beside its labels.
pub const TIME: &str = "@timestamp";
pub const VALUE: &str = "@value";

/// The fields of a metric that has `labels`.
#[must_use]
pub fn mappings(labels: &[String]) -> Mappings {
    let mut mappings = Mappings::default();
    let labels = labels
        .iter()
        .map(|label| (label.clone(), FieldType::Keyword));
    mappings.properties.extend(labels);
    let own = [(TIME, FieldType::Date(None)), (VALUE, FieldType::Double)];
    let own = own.map(|(name, kind)| (name.to_owned(), kind));
    mappings.properties.extend(own);
    mappings
}

/// The columns of a metric with `mappings`, in the order of the plugin's map of them.
#[must_use]
pub fn columns(mappings: &Mappings) -> Vec<Column> {
    let labels = mappings.properties.keys().map(String::as_str);
    let mut names: Vec<&str> = labels
        .filter(|name| ![TIME, VALUE].contains(name))
        .collect();
    names.extend([TIME, VALUE]);
    java_hash::in_map_order(&mut names, |name| name);
    let column = |name: &str| {
        let kind = mappings.properties.get(name)?.clone();
        Some(Column::plain(name, kind))
    };
    names.into_iter().filter_map(column).collect()
}

/// What a column of a `stats` shows.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Shown {
    Value { is_whole: bool },
    Time,
    Label(String),
}

/// A `stats` that Prometheus computes.
#[derive(Debug, Clone, PartialEq)]
struct Grouped {
    function: &'static str,
    by: Vec<String>,
    step: String,
    columns: Vec<(Column, Shown)>,
}

/// What is asked of a metric.
#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    selected: Selected,
    /// The seconds that the conditions are about.
    ends: (Option<i64>, Option<i64>),
    grouped: Option<Grouped>,
    /// The commands left for the rows.
    pub rest: Vec<Command>,
}

/// Something that Prometheus does not do.
fn not_there(what: &str) -> SqlError {
    refused(
        "SemanticCheckException",
        format!("Prometheus Datasource doesn't support {what} in where command."),
    )
}

/// What `query` asks of `metric`, which has `mappings`.
///
/// # Errors
///
/// A field that the metric does not have, a condition of its time that is no bound, and a `stats` that Prometheus
/// does not compute.
pub fn ask(query: Query, metric: &str, mappings: &Mappings) -> Result<Asked, SqlError> {
    if !query.terms.is_empty() {
        return Err(not_there("query_string"));
    }
    let query = unqualified(
        Query {
            index: metric.to_owned(),
            ..query
        },
        mappings,
    );
    let mut commands = query.commands.into_iter().peekable();
    let mut found = filter::Found::default();
    let mut is_filtered = false;
    while let Some(Command::Where(condition)) =
        commands.next_if(|command| matches!(command, Command::Where(_)) && !command.asks())
    {
        Computed::condition(&condition, mappings, Dialect::Ppl)?;
        found.add(&condition)?;
        is_filtered = true;
    }
    let stats = commands.next_if(|command| matches!(command, Command::Stats(_)));
    let grouped = match &stats {
        Some(Command::Stats(stats)) => {
            if let Some(left) = found.in_the_way() {
                return Err(not_there(&filter::named(left)));
            }
            found.left.clear();
            super::plan::check(stats, mappings)?;
            Some(grouped(stats, mappings)?)
        }
        _ => None,
    };
    let left = found.left.into_iter().map(Command::Where);
    Ok(Asked {
        selected: Selected {
            metric: metric.to_owned(),
            labels: is_filtered.then_some(found.labels),
        },
        ends: (found.start, found.end),
        grouped,
        rest: left.chain(commands).collect(),
    })
}

/// `stats` as Prometheus computes it.
fn grouped(stats: &Select, mappings: &Mappings) -> Result<Grouped, SqlError> {
    let wrong = |details: String| refused("SemanticCheckException", details);
    let mut aggregates = Vec::new();
    for column in stats.columns.named() {
        column.item.expr().aggregates(&mut aggregates);
    }
    let [aggregate] = aggregates.as_slice() else {
        return Err(wrong(
            "Prometheus Catalog doesn't multiple aggregations in stats command".to_owned(),
        ));
    };
    let name = aggregate.function.name();
    let function = FUNCTIONS.into_iter().find(|function| *function == name);
    let Some(function) = function.filter(|_| !aggregate.distinct && aggregate.filter.is_none())
    else {
        return Err(wrong(format!(
            "Prometheus Catalog only supports [{}] aggregations.",
            FUNCTIONS.join(", ")
        )));
    };
    let is_of_value = match &aggregate.argument {
        None => function == "count",
        Some(Expr::Field(field)) => field == VALUE,
        Some(_) => false,
    };
    if !is_of_value {
        return Err(wrong(format!(
            "Prometheus Catalog only aggregates the field [{VALUE}]"
        )));
    }
    let mut step = None;
    let mut by = Vec::new();
    let mut shown = Vec::new();
    for column in stats.columns.named() {
        shown.push(match column.item.expr() {
            Expr::Span(of, size) if *of == Expr::Field(TIME.to_owned()) => {
                step = Some(size);
                Shown::Time
            }
            Expr::Field(label) => {
                by.push(label.clone());
                Shown::Label(label)
            }
            _ => Shown::Value {
                is_whole: function == "count",
            },
        });
    }
    let step = step.ok_or_else(|| {
        wrong("Prometheus Catalog doesn't support aggregations without span expression".to_owned())
    })?;
    let columns = Grouping::of_index(stats, mappings, Dialect::Ppl)?.columns;
    Ok(Grouped {
        function,
        by,
        step: written(&step)?,
        columns: columns.into_iter().zip(shown).collect(),
    })
}

/// `step` as Prometheus reads it.
fn written(step: &Step) -> Result<String, SqlError> {
    let unit = match step.unit {
        Some(Unit::Second) => "s",
        Some(Unit::Minute) => "m",
        Some(Unit::Hour) => "h",
        Some(Unit::Day) => "d",
        Some(Unit::Week) => "w",
        Some(Unit::Year) => "y",
        None => {
            return Err(refused(
                "SemanticCheckException",
                "Missing TimeUnit in the span expression",
            ));
        }
        Some(_) => {
            return Err(refused(
                "SemanticCheckException",
                "Prometheus Catalog only supports spans of seconds, minutes, hours, days, weeks and years",
            ));
        }
    };
    Ok(format!("{}{unit}", step.size))
}

impl Asked {
    /// The query for Prometheus, where the time of day is the second `now`.
    #[must_use]
    pub fn range(&self, now: i64) -> Range {
        let range = Range::of(&self.selected, self.ends, now);
        match &self.grouped {
            Some(grouped) => range.grouped(grouped.function, &grouped.by, grouped.step.clone()),
            None => range,
        }
    }

    /// The rows of `series`, of a metric with `mappings`.
    #[must_use]
    pub fn table(&self, mappings: &Mappings, series: &[Series]) -> Table {
        let Some(grouped) = &self.grouped else {
            let columns = columns(mappings);
            let rows = series.iter().flat_map(|series| {
                let row = |(at, value): &(i64, Value)| {
                    let cells = columns.iter().map(|column| match column.name.as_str() {
                        TIME => timestamp(*at).into(),
                        VALUE => value.clone(),
                        label => series.labels.get(label).cloned().unwrap_or_default(),
                    });
                    cells.collect::<Vec<_>>()
                };
                series.values.iter().map(row)
            });
            let rows = rows.collect();
            return Table::of_groups(columns, rows);
        };
        let rows = series.iter().flat_map(|series| {
            let row = |(at, value): &(i64, Value)| {
                let cells = grouped.columns.iter();
                let cells = cells.map(|(_, shown)| shown.cell(&series.labels, *at, value));
                cells.collect::<Vec<_>>()
            };
            series.values.iter().map(row)
        });
        let rows = rows.collect();
        let columns = grouped.columns.iter();
        Table::of_groups(columns.map(|(column, _)| column.clone()).collect(), rows)
    }
}

impl Shown {
    fn cell(&self, labels: &Map<String, Value>, at: i64, value: &Value) -> Value {
        match self {
            Self::Value { is_whole: false } => value.clone(),
            Self::Value { is_whole: true } => {
                let whole = value.as_f64().map(|value| format!("{value:.0}"));
                whole.and_then(|whole| whole.parse::<i64>().ok()).into()
            }
            Self::Time => timestamp(at).into(),
            Self::Label(name) => labels.get(name).cloned().unwrap_or_default(),
        }
    }
}

/// A table of texts.
fn texts(names: &[&str], rows: Vec<Vec<Value>>) -> Table {
    let columns = names
        .iter()
        .map(|name| Column::plain(*name, FieldType::Keyword));
    Table::of_groups(columns.collect(), rows)
}

/// `source = prom.information_schema.tables`: the metrics of `source`.
#[must_use]
pub fn listed(source: &str, metrics: Vec<Metric>) -> Table {
    let rows = metrics.into_iter().map(|metric| {
        let Metric {
            name,
            kind,
            unit,
            help,
        } = metric;
        [
            source.to_owned(),
            "default".to_owned(),
            name,
            kind,
            unit,
            help,
        ]
        .map(Value::from)
        .to_vec()
    });
    let names = [
        "TABLE_CATALOG",
        "TABLE_SCHEMA",
        "TABLE_NAME",
        "TABLE_TYPE",
        "UNIT",
        "REMARKS",
    ];
    texts(&names, rows.collect())
}

/// `describe prom.up`: the fields of `metric` in the `schema` of `source`.
#[must_use]
pub fn described((source, schema): (&str, &str), metric: &str, mappings: &Mappings) -> Table {
    let rows = columns(mappings).into_iter().map(|column| {
        let kind = super::type_name(&column.kind);
        [source, schema, metric, &column.name, kind]
            .map(Value::from)
            .to_vec()
    });
    let names = [
        "TABLE_CATALOG",
        "TABLE_SCHEMA",
        "TABLE_NAME",
        "COLUMN_NAME",
        "DATA_TYPE",
    ];
    texts(&names, rows.collect())
}

/// `show datasources`: the names of the sources.
#[must_use]
pub fn sources(names: &[String]) -> Table {
    let row = |name: &String| vec![name.clone().into(), "PROMETHEUS".into()];
    texts(
        &["DATASOURCE_NAME", "CONNECTOR_TYPE"],
        names.iter().map(row).collect(),
    )
}

/// The rows of a `query_range`: one for each series, with lists of its times and values.
#[must_use]
pub fn ranges(series: Vec<Series>) -> Table {
    let rows = series.into_iter().map(|series| {
        let (times, values): (Vec<Value>, Vec<Value>) = series
            .values
            .into_iter()
            .map(|(at, value)| (Value::from(timestamp(at)), value))
            .unzip();
        vec![series.labels.into(), times.into(), values.into()]
    });
    Table::of_groups(
        vec![
            Column::plain("@labels", Kind::object()),
            Column::plain(TIME, Kind::list(Kind::TIMESTAMP)),
            Column::plain(VALUE, Kind::list(FieldType::Double)),
        ],
        rows.collect(),
    )
}

/// The rows of a `query_exemplars`: one for each series, with the list of its exemplars.
#[must_use]
pub fn exemplars(found: Vec<(Value, Value)>) -> Table {
    Table::of_groups(
        vec![
            Column::plain("seriesLabels", Kind::object()),
            Column::plain("exemplars", Kind::list(Kind::object())),
        ],
        found
            .into_iter()
            .map(|(labels, exemplars)| vec![labels, exemplars])
            .collect(),
    )
}

#[cfg(test)]
mod tests;
