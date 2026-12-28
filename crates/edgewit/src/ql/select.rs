//! Running a `SELECT` of SQL: on one index, or on several tables and on the rows of other `SELECT`s (ADR 0331), each read
//! once and one after another.

use std::{borrow::Cow, future::Future, pin::Pin, sync::Arc};

use edgewit_core::sql::{
    SqlError,
    dsl::MAX_ROWS,
    expression::{Context, Dialect, Expr},
    grouped::Grouping,
    join::{Fetch, Join, Rows, Schema},
    kind::Kind,
    limits,
    memory::{self, Kept},
    parser::{Select, Source},
    rows::{self, Column},
    subquery,
};
use serde_json::{Value, json};

use super::{Runner, merged};
use crate::search::listening;

/// The columns and the rows of a statement.
pub(crate) type Answer = (Vec<Column>, Vec<Vec<Value>>);

/// Whose rows they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum For {
    /// The client, who gets as many as a search answers.
    Client,
    /// A statement around it, which needs all.
    Statement,
}

impl Runner<'_> {
    /// The columns and the rows of `select`.
    pub fn answer<'a>(
        &'a self,
        select: &'a Select,
        whose: For,
    ) -> Pin<Box<dyn Future<Output = Result<Answer, SqlError>> + Send + 'a>> {
        Box::pin(async move {
            // What the answers of its subqueries keep is held while the statement runs.
            let mut kept = Kept::default();
            let mut constant = Cow::Borrowed(select);
            loop {
                let subqueries = constant.subqueries();
                if subqueries.is_empty() {
                    break;
                }
                let found = self.answers(&subqueries, &mut kept).await?;
                let replaced = constant.replaced(&|part| {
                    let answer = found.iter().find(|(subquery, _)| subquery == part);
                    answer.map(|(_, answer)| answer.clone())
                });
                constant = Cow::Owned(replaced);
            }
            let select = &*constant;
            if !select.tables.is_empty() {
                return self.joined(select, whose).await;
            }
            let wanted = select
                .limit
                .map(|limit| limit.saturating_add(select.offset));
            // A client's statement without a limit is one search: it answers in the order of the documents.
            let is_long =
                wanted.map_or(matches!(whose, For::Statement), |wanted| wanted > MAX_ROWS);
            if select.reads() && !select.is_grouped() && is_long {
                return self.joined(&select.as_table(), whose).await;
            }
            self.single(select).await
        })
    }

    /// What each of `subqueries` stands for, those that are the same asked once.
    async fn answers(
        &self,
        subqueries: &[&Expr],
        kept: &mut Kept,
    ) -> Result<Vec<(Expr, Expr)>, SqlError> {
        let mut found: Vec<(Expr, Expr)> = Vec::new();
        for part in subqueries {
            if found.iter().any(|(known, _)| known == *part) {
                continue;
            }
            let Some(asked) = subquery::asked(part) else {
                continue;
            };
            let (columns, rows) = self.answer(&asked, For::Statement).await?;
            kept.grew(memory::size_sent(&rows), "subquery", Dialect::Sql)?;
            let answer = subquery::answered(part, &columns, rows)?;
            found.push(((*part).clone(), answer));
        }
        Ok(found)
    }

    /// The answer of `select`, which reads one index or none.
    async fn single(&self, select: &Select) -> Result<Answer, SqlError> {
        let context = Context::new(Dialect::Sql);
        let mappings = if select.reads() {
            merged(&self.indices(&select.index)?)
        } else {
            merged(&[])
        };
        if select.is_grouped() {
            let grouping = Grouping::of_index(select, &mappings, Dialect::Sql)?;
            let columns = grouping.columns.clone();
            let rows = self.grouped(select, grouping, (&mappings, context)).await?;
            return Ok((columns, rows));
        }
        let columns = rows::columns(select, &mappings)?;
        let sources = if select.reads() {
            self.sources(select, &mappings, &context).await?
        } else {
            vec![json!({})]
        };
        let rows = sources
            .iter()
            .map(|source| rows::row(&columns, source, &context))
            .collect::<Result<_, _>>()?;
        Ok((columns, rows))
    }

    /// The answer of `select` from its tables.
    async fn joined(&self, select: &Select, whose: For) -> Result<Answer, SqlError> {
        let context = Context::new(Dialect::Sql);
        // Every table is known before the first is read: a mistake costs no search.
        let mut schemas = Vec::new();
        let mut known = Vec::new();
        for table in &select.tables {
            match &table.source {
                Source::Index(index) => {
                    let indices = self.indices(index)?;
                    let as_one = merged(&indices);
                    let each = indices.into_iter().map(|(_, mappings)| mappings);
                    schemas.push(Schema::Index(Box::new(as_one), each.collect()));
                    known.push(None);
                }
                Source::Select(inner) => {
                    let (columns, rows) = self.answer(inner, For::Statement).await?;
                    schemas.push(Schema::Rows(named(inner, columns)));
                    known.push(Some(rows));
                }
            }
        }
        let most = match whose {
            For::Client => limits::node().rows.max(MAX_ROWS),
            For::Statement => u64::MAX,
        };
        let join = Arc::new(Join::new(select, schemas, (context, most))?);
        let mut rows = Rows::default();
        for (at, (table, known)) in select.tables.iter().zip(known).enumerate() {
            let next = match (&table.source, join.fetch(at, &rows)?, known) {
                (Source::Index(index), Some(fetch), _) => {
                    self.fetched(index, &fetch, (&join, &mut rows), &context)
                        .await?
                }
                (_, _, known) => {
                    let known = known.unwrap_or_default();
                    join.keep(&mut rows, &known)?;
                    known
                }
            };
            let join = Arc::clone(&join);
            rows = off(move || join.matched(rows, next)).await?;
        }
        off(move || join.answer(rows)).await
    }

    /// The rows of the documents of `index` that `fetch` finds, counted in `rows`.
    async fn fetched(
        &self,
        index: &str,
        fetch: &Fetch,
        (join, rows): (&Join, &mut Rows),
        context: &Context,
    ) -> Result<Vec<Vec<Value>>, SqlError> {
        let mut found = Vec::new();
        self.each_page(index, fetch.body.clone(), |page| {
            let more = fetch.rows(&page, context)?;
            join.keep(rows, &more)?;
            found.extend(more);
            Ok(false)
        })
        .await?;
        Ok(found)
    }
}

/// Runs `work` in its turn among the node's searches.
pub(super) async fn off<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, SqlError> + Send + 'static,
) -> Result<T, SqlError> {
    match listening(work).await {
        Ok(done) => done,
        Err(panicked) => std::panic::resume_unwind(panicked.into_panic()),
    }
}

/// The `columns` of `select` as a statement around it names them.
fn named(select: &Select, columns: Vec<Column>) -> Vec<(String, Kind)> {
    columns
        .into_iter()
        .map(|column| {
            let name = column.alias.unwrap_or(column.name);
            (select.outer_name(&name).to_owned(), column.kind)
        })
        .collect()
}
