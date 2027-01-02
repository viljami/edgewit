//! Running a query of PPL (ADR 0048, ADR 0409): its search, then its commands on the rows, with the rows of the searches
//! that they read.

use std::{future::Future, pin::Pin};

use edgewit_core::{
    mapping::Mappings,
    ppl::{
        command::{Command, Kept as Rows},
        parser::Query,
        plan::{self, Plan, Reading, needed},
        table::Table,
    },
    sql::{
        SqlError, catalog, dsl,
        expression::{Context, Dialect},
        grouped::Grouping,
        limits,
        memory::Kept,
    },
};

use serde_json::json;

use super::{Runner, merged, select::off};

/// What the memory of a query's rows is called in the error of too much of it.
pub(super) const WHAT: &str = "ppl";

/// Rows on their way.
type Coming<'a> = Pin<Box<dyn Future<Output = Result<Table, SqlError>> + Send + 'a>>;

impl Runner<'_> {
    /// The rows of `query`, at least the first `most` of them where there are so many; `None` for all.
    pub fn table(&self, mut query: Query, most: Option<u64>) -> Coming<'_> {
        Box::pin(async move {
            // What the rows of the searches keep is held while the query runs.
            let mut kept = Kept::default();
            let tail = self.split(&mut query, &mut kept).await?;
            if tail.is_empty() {
                return self.searched(query, most, &mut kept).await;
            }
            let first = needed(&tail, most);
            let table = self.searched(query, first, &mut kept).await?;
            kept.grew(table.size(), WHAT, Dialect::Ppl)?;
            self.after(table, &tail, most, &mut kept).await
        })
    }

    /// The rows of `query`, whose searches in brackets are answered.
    fn searched<'a>(&'a self, query: Query, most: Option<u64>, kept: &'a mut Kept) -> Coming<'a> {
        Box::pin(async move {
            if query.index.is_empty() {
                let table = Table::empty();
                return self.after(table, &query.commands, most, kept).await;
            }
            let names = [Some(query.index.clone()), query.alias.clone()];
            if let Some(metric) = self.metric(&query.index)? {
                let (mut table, left) = self.measured(query, &metric).await?;
                for name in names.iter().flatten() {
                    table = table.called(name);
                }
                kept.grew(table.size(), WHAT, Dialect::Ppl)?;
                return self.after(table, &left.commands, most, kept).await;
            }
            let mappings = merged(&self.indices(&query.index)?);
            let planned = plan::plan(&plan::unqualified(query, &mappings))?;
            plan::check(&planned.select, &mappings)?;
            let context = Context::new(Dialect::Ppl);
            let Plan { select, .. } = &planned;
            let (mut table, rest) = if select.is_grouped() {
                let grouping = Grouping::of_index(select, &mappings, Dialect::Ppl)?;
                let columns = grouping.columns.clone();
                let rows = self.grouped(select, grouping, (&mappings, context)).await?;
                (Table::of_groups(columns, rows), planned.rest)
            } else {
                let reading = planned.reading(most);
                let table = self.read(&reading, (&mappings, &context), kept).await?;
                (table, reading.rest)
            };
            for name in names.iter().flatten() {
                table = table.called(name);
            }
            self.after(table, &rest, most, kept).await
        })
    }

    /// The rows that `reading` reads.
    async fn read(
        &self,
        reading: &Reading,
        (mappings, context): (&Mappings, &Context),
        kept: &mut Kept,
    ) -> Result<Table, SqlError> {
        let select = &reading.select;
        if !reading.is_paged {
            let sources = self.sources(select, mappings, context).await?;
            return Table::of_sources(mappings, &sources)
                .sorted(&select.order)?
                .apply(&reading.each);
        }
        let mut search = dsl::search(select, mappings, context)?;
        if let Some(body) = search.body.as_object_mut() {
            body.remove("from");
            // Without an order, no score is asked for.
            body.entry("sort").or_insert_with(|| json!(["_doc"]));
        }
        let mut found: Option<Table> = None;
        self.each_page(&select.index, search.body, |page| {
            let mut sources = Vec::with_capacity(page.len());
            for source in page {
                let mut is_met = true;
                for condition in &search.rest {
                    is_met = is_met && condition.is_met(&source, context)?;
                }
                if is_met {
                    sources.push(source);
                }
            }
            let mut next = Table::of_sources(mappings, &sources).apply(&reading.each)?;
            next.prune();
            kept.grew(next.size(), WHAT, Dialect::Ppl)?;
            let table = match found.take() {
                Some(table) => table.then(next),
                None => next,
            };
            let has_enough = reading
                .most
                .is_some_and(|most| u64::try_from(table.len()).is_ok_and(|len| len >= most));
            found = Some(table);
            Ok(has_enough)
        })
        .await?;
        let mut table = match found {
            Some(table) => table,
            None => Table::of_sources(mappings, &[]).apply(&reading.each)?,
        };
        if let Some(most) = reading.most {
            table.cut(most);
        }
        table.sorted(&select.order)
    }

    /// `table` after `commands`, of whose rows the first `most` are needed.
    async fn after(
        &self,
        mut table: Table,
        commands: &[Command],
        most: Option<u64>,
        kept: &mut Kept,
    ) -> Result<Table, SqlError> {
        for (at, command) in commands.iter().enumerate() {
            let most = needed(&commands[at + 1..], most);
            if command.asks() {
                let command = self.settled(command.clone(), &table, kept).await?;
                table = if command.asks() {
                    self.told(table, command, kept).await?
                } else {
                    off(move || table.step(command, Vec::new())).await?
                };
                continue;
            }
            let mut found = Vec::new();
            if let Command::Describe(index) = command {
                if let Some(metric) = self.metric(index)? {
                    table = self.told_of(&metric).await?;
                    continue;
                }
                let mappings = merged(&self.indices(index)?);
                let rows = catalog::described(self.cluster_name, index, &mappings);
                table = Table::of_groups(catalog::field_columns(), rows);
                continue;
            }
            if let Command::Rest(rest) = command {
                table = self.health(rest).await?;
                continue;
            }
            if let Command::Sources = command {
                table = self.sources_shown().await?;
                continue;
            }
            if let Command::Outside(outside) = command {
                table = self.outside(outside).await?;
                kept.grew(table.size(), WHAT, Dialect::Ppl)?;
                continue;
            }
            if let Command::Learn(learn) = command {
                table = self.learned(table, learn).await?;
                continue;
            }
            if let Command::AppendPipe(inner) = command {
                kept.grew(table.size(), WHAT, Dialect::Ppl)?;
                found.push(Box::pin(self.after(table.clone(), inner, None, kept)).await?);
            }
            let of_search = match command {
                Command::Append(_) | Command::AppendColumns { .. } | Command::Union { .. } => most,
                // A row is kept or not by whether it meets one of all.
                Command::Join(join) if !matches!(join.kept, Rows::Matched | Rows::Unmatched) => {
                    limits::node().join_rows
                }
                _ => None,
            };
            for search in command.searches() {
                let mut next = self.table(search.clone(), of_search).await?;
                if let (Command::Join(_), Some(most)) = (command, of_search) {
                    next.cut(most);
                }
                kept.grew(next.size(), WHAT, Dialect::Ppl)?;
                found.push(next);
            }
            let brings = !found.is_empty();
            let command = command.clone();
            table = off(move || table.step(command, found)).await?;
            if brings {
                if let Some(most) = most {
                    table.cut(most);
                }
                kept.grew(table.size(), WHAT, Dialect::Ppl)?;
            }
        }
        Ok(table)
    }
}
