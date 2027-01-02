//! Searches in brackets in the expressions of PPL (ADR 0447). One that names no field of the rows around it is answered
//! first and stands there as a constant, which the search around it can look up. Another runs once, up to the first
//! command that names such a field; the rest of it runs in memory for the rows around it.

use std::{future::Future, pin::Pin};

use edgewit_core::{
    mapping::FieldType,
    ppl::{
        command::{Command, Own, Rest},
        illegal, metrics,
        parser::Query,
        subsearch::Ask,
        table::{
            Table,
            within::{Answers, Step},
        },
    },
    sql::{SqlError, catalog, expression::Dialect, expression::Expr, memory::Kept},
};

use super::{Runner, merged, pipeline::WHAT, select::off};

type Coming<'a, T> = Pin<Box<dyn Future<Output = Result<T, SqlError>> + Send + 'a>>;

impl Runner<'_> {
    /// Answers the searches in brackets of `query` that need none of its rows. Takes off the commands from the first that
    /// has another one.
    pub(super) async fn split(
        &self,
        query: &mut Query,
        kept: &mut Kept,
    ) -> Result<Vec<Command>, SqlError> {
        let Some(last) = query.commands.iter().rposition(Command::asks) else {
            return Ok(Vec::new());
        };
        let mut shape = self.start(query).await?;
        for at in 0..=last {
            let command = self.settled(query.commands[at].clone(), &shape, kept);
            let command = command.await?;
            let is_open = command.asks();
            query.commands[at] = command;
            if is_open {
                return Ok(query.commands.split_off(at));
            }
            match self.shape(shape, &query.commands[at]).await {
                Ok(next) => shape = next,
                // The command says what is wrong when it runs.
                Err(_) => return Ok(query.commands.split_off(at)),
            }
        }
        Ok(Vec::new())
    }

    /// `command` on rows like those of `around`, with a constant for each search in brackets that has one.
    pub(super) fn settled<'a>(
        &'a self,
        command: Command,
        around: &'a Table,
        kept: &'a mut Kept,
    ) -> Coming<'a, Command> {
        Box::pin(async move {
            let mut told = Vec::new();
            for search in command.asked() {
                let mut own = search.clone();
                own.query = self.within(own.query, around, kept).await?;
                let is_open = own
                    .query
                    .commands
                    .iter()
                    .any(|command| !command.read_around().is_empty());
                let mut constant = None;
                if !is_open {
                    let mut table = self.table(own.query.clone(), own.most()).await?.finished();
                    if let Some(most) = own.most() {
                        table.cut(most);
                    }
                    kept.grew(table.size(), WHAT, Dialect::Ppl)?;
                    constant = own.constant(&table.columns, table.rows())?;
                }
                told.push((
                    search,
                    constant.unwrap_or_else(|| Expr::Search(Box::new(own))),
                ));
            }
            Ok(command.told(&|search| {
                let found = told.iter().find(|(other, _)| other == search);
                found.map(|(_, constant)| constant.clone())
            }))
        })
    }

    /// `query`, in brackets, with the fields that it has not itself marked as those of the rows `around` it, and its own
    /// searches in brackets settled.
    async fn within(
        &self,
        mut query: Query,
        around: &Table,
        kept: &mut Kept,
    ) -> Result<Query, SqlError> {
        let mut shape = self.start(&query).await?;
        let commands = std::mem::take(&mut query.commands);
        let mut commands = commands.into_iter();
        for command in commands.by_ref() {
            let own = command.around(&|name| {
                let is_own = shape.finds(name).is_some();
                around.finds(name).filter(|_| !is_own)
            });
            let own = if own.asks() {
                self.settled(own, &shape, kept).await?
            } else {
                own
            };
            let next = self.shape(shape.within(around), &own).await;
            query.commands.extend(own.own_first());
            match next {
                Ok(next) => shape = next.alone(),
                // The command says what is wrong when it runs.
                Err(_) => break,
            }
        }
        query.commands.extend(commands);
        Ok(query)
    }

    /// The table that `query` starts with, without rows.
    async fn start(&self, query: &Query) -> Result<Table, SqlError> {
        if query.index.is_empty() {
            return Ok(Table::empty());
        }
        let table = match self.metric(&query.index)? {
            Some(metric) => self.unmeasured(&metric).await?,
            None => Table::of_sources(&merged(&self.indices(&query.index)?), &[]),
        };
        let names = [Some(&query.index), query.alias.as_ref()];
        let names = names.into_iter().flatten();
        Ok(names.fold(table, |table, name| table.called(name)))
    }

    /// The table after `query`, without rows, whose commands read the fields of `around`.
    fn shaped<'a>(&'a self, query: &'a Query, around: Option<&'a Table>) -> Coming<'a, Table> {
        Box::pin(async move {
            let mut table = self.start(query).await?;
            for command in &query.commands {
                table = match around {
                    Some(around) => self.shape(table.within(around), command).await?.alone(),
                    None => self.shape(table, command).await?,
                };
            }
            Ok(table.finished())
        })
    }

    /// `table`, which has no rows, after `command`.
    fn shape<'a>(&'a self, table: Table, command: &'a Command) -> Coming<'a, Table> {
        Box::pin(async move {
            if let Command::Describe(_) = command {
                return Ok(Table::of_groups(catalog::field_columns(), Vec::new()));
            }
            if let Command::Rest(_) = command {
                return Ok(Table::of_groups(vec![Rest::column()], Vec::new()));
            }
            if let Command::Sources = command {
                return Ok(metrics::sources(&[]));
            }
            if let Command::Outside(outside) = command {
                return Ok(match outside.asked()? {
                    Own::Range(_) => metrics::ranges(Vec::new()),
                    Own::Exemplars { .. } => metrics::exemplars(Vec::new()),
                });
            }
            let mut found = Vec::new();
            for search in command.searches() {
                found.push(self.shaped(search, None).await?);
            }
            if let Command::AppendPipe(inner) = command {
                let mut after = table.clone();
                for command in inner {
                    after = self.shape(after, command).await?;
                }
                found.push(after);
            }
            let searches = command.asked();
            if searches.is_empty() {
                return table.step(command.clone(), found);
            }
            let mut answers: Vec<Answers> = Vec::new();
            for search in &searches {
                let kind = match &search.ask {
                    Ask::Value => {
                        let columns = self.shaped(&search.query, Some(&table)).await?.columns;
                        search.check(&columns)?;
                        columns.into_iter().next().map(|column| column.kind)
                    }
                    Ask::Exists | Ask::In(_) => None,
                };
                answers.push((
                    kind.unwrap_or_else(|| FieldType::Boolean.into()),
                    Vec::new(),
                ));
            }
            table.told(command.clone().numbered(&searches), found, answers)
        })
    }

    /// `table` after `command`, whose searches in brackets are answered for each row.
    pub(super) async fn told(
        &self,
        mut table: Table,
        command: Command,
        kept: &mut Kept,
    ) -> Result<Table, SqlError> {
        let searches = command.asked();
        let mut answers = Vec::new();
        for search in &searches {
            let mut query = search.query.clone();
            let first = query
                .commands
                .iter()
                .position(|command| !command.read_around().is_empty());
            let after = query
                .commands
                .split_off(first.unwrap_or(query.commands.len()));
            let mut held = Kept::default();
            // The rows of the others are counted for each row around them.
            let most = search.most().filter(|_| matches!(search.ask, Ask::In(_)));
            let mut own = self.table(query, most).await?;
            if let Some(most) = most {
                own.cut(most);
            }
            held.grew(own.size(), WHAT, Dialect::Ppl)?;
            let mut steps: Vec<Step> = Vec::new();
            for command in after {
                if command.asks() {
                    return Err(illegal(
                        "A search in brackets in another cannot name fields of the rows around it after a command that does",
                    ));
                }
                let mut found = Vec::new();
                for search in command.searches() {
                    let next = self.table(search.clone(), None).await?;
                    held.grew(next.size(), WHAT, Dialect::Ppl)?;
                    found.push(next);
                }
                steps.push((command, found));
            }
            let search = search.clone();
            let answered = off(move || {
                let answers = table.answered(&search, own, steps)?;
                Ok((table, answers))
            });
            let answer;
            (table, answer) = answered.await?;
            answers.push(answer);
        }
        kept.grew(table.size(), WHAT, Dialect::Ppl)?;
        let command = command.numbered(&searches);
        off(move || table.told(command, Vec::new(), answers)).await
    }
}
