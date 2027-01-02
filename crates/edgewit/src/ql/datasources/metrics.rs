//! Running the part of a PPL query that a Prometheus server answers (ADR 0513): `source = prom.up`,
//! `source = prom.query_range(…)`, `describe prom.up` and `show datasources`.

use edgewit_core::{
    mapping::Mappings,
    ppl::{
        command::{Outside, Own},
        explain,
        metrics::{self, Asked},
        parser::Query,
        table::Table,
    },
    search::now,
    sql::{SqlError, explain::Step, rows::timestamp},
};
use edgewit_datasource::{Fault, answer, promql::Range, source::Source, with_query};
use serde_json::Value;

use super::{
    client::{Call, find},
    reason, store,
};
use crate::ql::{Runner, select::off};

/// Where the metrics of a source are listed.
const SCHEMA: &str = "information_schema";
const TABLES: &str = "tables";

/// What a name of a query leads to outside Edgewit.
pub(in crate::ql) struct Metric {
    source: Source,
    schema: String,
    name: String,
}

impl Metric {
    /// Whether it is the list of all metrics.
    fn is_list(&self) -> bool {
        self.schema == SCHEMA
    }
}

/// `fault` as an answer to PPL has it.
fn told(fault: Fault) -> SqlError {
    SqlError {
        status: fault.status,
        kind: fault.kind.to_owned(),
        reason: reason(fault.status, "Invalid Query").to_owned(),
        details: fault.details,
    }
}

impl Runner<'_> {
    /// The metric that `index` names, `None` when it names no data source.
    ///
    /// # Errors
    ///
    /// The source is not for the caller, or has no such table.
    pub(in crate::ql) fn metric(&self, index: &str) -> Result<Option<Metric>, SqlError> {
        let parts: Vec<&str> = index.split('.').collect();
        let (source, schema, name) = match parts.as_slice() {
            [source, name] => (source, "default", name),
            [source, .., schema, name] => (source, *schema, name),
            _ => return Ok(None),
        };
        if index.contains(',') {
            return Ok(None);
        }
        let Some(found) = find(&self.held.node, self.reader, source).map_err(told)? else {
            return Ok(None);
        };
        if schema == SCHEMA && *name != TABLES {
            let why = format!("Information Schema doesn't contain {name} table");
            return Err(told(Fault::bad(why)));
        }
        Ok(Some(Metric {
            source: found,
            schema: schema.to_owned(),
            name: (*name).to_owned(),
        }))
    }

    /// The `data` that `source` answers to a `GET` of `path`.
    async fn data_of(&self, source: &Source, path: &str) -> Result<Value, SqlError> {
        let node = &self.held.node;
        let answer = Box::pin(node.sources.ask(node, source, Call::get(path))).await;
        let read = answer.and_then(|(status, body)| answer::data(status, &body));
        read.map_err(told)
    }

    /// The fields of `metric`.
    async fn labels(&self, metric: &Metric) -> Result<Mappings, SqlError> {
        let path = with_query("/api/v1/labels", &[("match[]", &metric.name)]);
        let labels = answer::labels(&self.data_of(&metric.source, &path).await?);
        Ok(metrics::mappings(&labels))
    }

    async fn ranged(
        &self,
        source: &Source,
        range: &Range,
    ) -> Result<Vec<answer::Series>, SqlError> {
        let path = with_query("/api/v1/query_range", &range.pairs());
        let data = self.data_of(source, &path).await?;
        answer::series(data).map_err(told)
    }

    /// What `query` asks of `metric`, and the metric's fields.
    async fn asked_of(&self, query: Query, metric: &Metric) -> Result<(Asked, Mappings), SqlError> {
        let mappings = self.labels(metric).await?;
        Ok((metrics::ask(query, &metric.name, &mappings)?, mappings))
    }

    async fn listed(&self, metric: &Metric) -> Result<Table, SqlError> {
        let data = self.data_of(&metric.source, "/api/v1/metadata").await?;
        Ok(metrics::listed(&metric.source.name, answer::metrics(&data)))
    }

    /// The rows of `query`, which starts with `metric`, and the commands that are left.
    pub(in crate::ql) async fn measured(
        &self,
        query: Query,
        metric: &Metric,
    ) -> Result<(Table, Query), SqlError> {
        let mut left = query.clone();
        if metric.is_list() {
            return Ok((self.listed(metric).await?, left));
        }
        let (asked, mappings) = self.asked_of(query, metric).await?;
        left.commands.clone_from(&asked.rest);
        let series = self
            .ranged(&metric.source, &asked.range(now() / 1000))
            .await?;
        let table = off(move || Ok(asked.table(&mappings, &series))).await?;
        Ok((table, left))
    }

    /// The columns of `metric`, without rows.
    pub(in crate::ql) async fn unmeasured(&self, metric: &Metric) -> Result<Table, SqlError> {
        if metric.is_list() {
            return Ok(metrics::listed(&metric.source.name, Vec::new()));
        }
        let mappings = self.labels(metric).await?;
        Ok(Table::of_groups(metrics::columns(&mappings), Vec::new()))
    }

    /// `describe` of `metric`.
    pub(in crate::ql) async fn told_of(&self, metric: &Metric) -> Result<Table, SqlError> {
        let mappings = self.labels(metric).await?;
        let place = (metric.source.name.as_str(), metric.schema.as_str());
        Ok(metrics::described(place, &metric.name, &mappings))
    }

    /// The steps that answer `query`, which starts with `metric`.
    pub(in crate::ql) async fn explained(
        &self,
        query: Query,
        metric: &Metric,
    ) -> Result<Vec<Step>, SqlError> {
        if metric.is_list() {
            let commands = query.commands;
            let table = metrics::listed(&metric.source.name, Vec::new());
            return explain::over(table, &commands, explain::scan(None));
        }
        let (asked, mappings) = self.asked_of(query, metric).await?;
        let scan = explain::scan(Some(asked.range(now() / 1000).to_string()));
        explain::over(asked.table(&mappings, &[]), &asked.rest, scan)
    }

    /// `show datasources`: those that the caller may ask.
    pub(in crate::ql) async fn sources_shown(&self) -> Result<Table, SqlError> {
        let node = &self.held.node;
        let mut names = Vec::new();
        if super::check(node, "").is_ok() {
            let stored = store::read(node).await;
            let stored = stored.map_err(|error| self.said(error))?;
            names.extend(stored.sources.into_keys());
        }
        Ok(metrics::sources(&names))
    }

    /// The rows of a function of a data source.
    pub(in crate::ql) async fn outside(&self, outside: &Outside) -> Result<Table, SqlError> {
        let asked = outside.asked()?;
        let source = find(&self.held.node, self.reader, &outside.source).map_err(told)?;
        let source = source.ok_or_else(|| {
            let name = &outside.source;
            told(Fault::missing(format!(
                "DataSource with name {name} doesn't exist."
            )))
        })?;
        match asked {
            Own::Range(range) => Ok(metrics::ranges(self.ranged(&source, &range).await?)),
            Own::Exemplars { query, start, end } => {
                let (start, end) = (start.to_string(), end.to_string());
                let pairs = [("query", query), ("start", start), ("end", end)];
                let path = with_query("/api/v1/query_exemplars", &pairs);
                let data = self.data_of(&source, &path).await?;
                Ok(metrics::exemplars(answer::exemplars(&data, &timestamp)))
            }
        }
    }
}
