//! What a search in brackets answers for each row around it (ADR 0447): the rows of the search that the first condition
//! with fields of both gives a row, then the commands after it on these. Rows with the same share one answer.

use std::{collections::HashMap, mem};

use serde_json::{Map, Value};

use super::{
    Table,
    among::{Among, Pairs},
    column,
    meet::{LEFT, Meeting, RIGHT},
};
use crate::{
    mapping::FieldType,
    ppl::{
        command::{AROUND, Command, named::renamed},
        field_not_found,
        subsearch::{Ask, Subsearch, only},
    },
    sql::{
        SqlError,
        expression::{Context, Dialect, Expr},
        kind::Kind,
        memory,
    },
};

/// What stands before the number of a search in brackets, as the name of the field with its answers.
const ANSWER: char = '[';

/// How many rows the answers kept for the next rows may have.
const MOST_KEPT: usize = 1 << 20;

/// A command after the first condition, and the rows of the searches that it reads.
pub type Step = (Command, Vec<Table>);

type Row = Map<String, Value>;

/// The type of the answers, and one for each row.
pub type Answers = (Kind, Vec<Value>);

/// The name of the field with the answers of the search `number`.
#[must_use]
pub fn answer(number: usize) -> Expr {
    Expr::Field(format!("{ANSWER}{number}"))
}

/// The answer that some rows of the search give.
enum Found {
    Told(Value),
    Listed(Among),
}

/// A search in brackets, ready to be asked for one row after another.
struct Asked<'a> {
    around: &'a Table,
    ask: &'a Ask,
    /// The search, without rows.
    own: Table,
    rows: Vec<Row>,
    steps: Vec<Step>,
    /// Whether two rows around have the same rows of the search or none in common.
    is_by_values: bool,
    /// The fields of the rows around that `steps` read.
    reads: Vec<(String, Kind)>,
    pairs: Pairs,
    context: Context,
}

impl Table {
    /// What the table calls the field `name`, if it has it.
    #[must_use]
    pub fn finds(&self, name: &str) -> Option<String> {
        if self.has(name) {
            return Some(name.to_owned());
        }
        self.known(name)
    }

    /// The table with a field `name` that is not shown, and has `values`.
    fn lent(&mut self, name: &str, kind: Kind, values: impl Iterator<Item = Value>) {
        self.available.push(column(name.to_owned(), kind));
        for (row, value) in self.rows.iter_mut().zip(values) {
            row.insert(name.to_owned(), value);
        }
    }

    /// The table, without rows, with the fields of the rows `around` it.
    #[must_use]
    pub fn within(mut self, around: &Self) -> Self {
        for field in &around.available {
            let name = format!("{AROUND}{}", field.name);
            self.available.push(column(name, field.kind.clone()));
        }
        self
    }

    /// The table without the fields that others lent it.
    #[must_use]
    pub fn alone(mut self) -> Self {
        let is_lent = |name: &str| name.starts_with([AROUND, ANSWER]);
        for fields in [&mut self.columns, &mut self.available] {
            fields.retain(|field| !is_lent(&field.name));
        }
        for row in &mut self.rows {
            row.retain(|name, _| !is_lent(name));
        }
        self
    }

    /// The table after `command`, in which the fields of [`answer`] have `answers`.
    ///
    /// # Errors
    ///
    /// Those of [`Table::step`].
    pub fn told(
        mut self,
        command: Command,
        found: Vec<Self>,
        answers: Vec<Answers>,
    ) -> Result<Self, SqlError> {
        for (number, (kind, values)) in answers.into_iter().enumerate() {
            self.lent(&format!("{ANSWER}{number}"), kind, values.into_iter());
        }
        Ok(self.step(command, found)?.alone())
    }

    /// What `search` answers for each row, whose rows are `own` and go through `steps`.
    ///
    /// # Errors
    ///
    /// Those of the commands, other columns than asked for, and several rows where a value is.
    pub fn answered(
        &mut self,
        search: &Subsearch,
        own: Self,
        mut steps: Vec<Step>,
    ) -> Result<Answers, SqlError> {
        let mut own = own.finished();
        let condition = match steps.first() {
            Some((Command::Where(condition), _)) => Some(own.of_both(condition)?),
            _ => None,
        };
        if condition.is_some() {
            steps.remove(0);
        }
        let mut meeting = Meeting::new(condition.as_ref(), self, &own)?;
        if search.ask == Ask::Exists && steps.is_empty() {
            meeting = meeting.any();
        }
        let around_rows = mem::take(&mut self.rows);
        let mut reads = Vec::new();
        for name in steps.iter().flat_map(|(command, _)| command.read_around()) {
            let kind = self.field(&name)?.kind;
            reads.push((name, kind));
        }
        let rows = mem::take(&mut own.rows);
        let mut asked = Asked {
            around: self,
            ask: &search.ask,
            own,
            rows,
            steps,
            is_by_values: meeting.is_by_values(),
            reads,
            pairs: Pairs::default(),
            context: Context::new(Dialect::Ppl),
        };
        let empty = asked.after(Some(&[]), &Row::new())?;
        search.check(&empty.columns)?;
        asked.pairs = Pairs::new(search.values(), asked.around, &empty)?;
        let kind = match (&search.ask, empty.columns.into_iter().next()) {
            (Ask::Value, Some(column)) => column.kind,
            _ => FieldType::Boolean.into(),
        };
        let mut answers = Vec::with_capacity(around_rows.len());
        let mut rows = Vec::with_capacity(around_rows.len());
        let mut known = Known::default();
        let mut take = |row: Row, met: Option<&[usize]>| {
            answers.push(asked.answer(met, &row, &mut known)?);
            rows.push(row);
            Ok(())
        };
        if condition.is_some() {
            meeting.each(around_rows, &asked.rows, |row, met| {
                take(row, Some(met.unwrap_or_default()))
            })?;
        } else {
            around_rows
                .into_iter()
                .try_for_each(|row| take(row, None))?;
        }
        self.rows = rows;
        Ok((kind, answers))
    }

    /// `condition` of a search in brackets, with the side before each of its fields.
    fn of_both(&self, condition: &Expr) -> Result<Expr, SqlError> {
        let mut names = Vec::new();
        condition.fields(&mut names);
        let own = names.iter().filter(|name| !name.starts_with(LEFT));
        let missing = own.clone().find(|name| self.finds(name).is_none());
        if let Some(missing) = missing {
            return Err(field_not_found(missing));
        }
        Ok(renamed(condition, &|name| {
            let own = Some(name).filter(|name| !name.starts_with(LEFT))?;
            self.finds(own).map(|own| format!("{RIGHT}{own}"))
        }))
    }
}

/// The answers so far, by the rows of the search and the values that they are made of.
#[derive(Default)]
struct Known {
    found: HashMap<(Option<Vec<usize>>, String), Found>,
    kept: usize,
}

impl Asked<'_> {
    /// The rows of the search at `met`, or all, after its commands for `row`.
    fn after(&self, met: Option<&[usize]>, row: &Row) -> Result<Table, SqlError> {
        let mut table = self.own.clone();
        table.rows = match met {
            Some(met) => met.iter().map(|at| self.rows[*at].clone()).collect(),
            None => self.rows.clone(),
        };
        for (command, found) in &self.steps {
            if command.read_around().is_empty() {
                table = table.stepped(command, found.clone())?;
                continue;
            }
            for (name, kind) in &self.reads {
                let value = row.get(name).cloned().unwrap_or_default();
                let values = std::iter::repeat(value);
                table.lent(&format!("{AROUND}{name}"), kind.clone(), values);
            }
            table = table.stepped(command, found.clone())?.alone();
        }
        Ok(table.finished())
    }

    /// The answer for `row`, which has the rows `met` of the search, or all.
    fn answer(
        &self,
        met: Option<&[usize]>,
        row: &Row,
        known: &mut Known,
    ) -> Result<Value, SqlError> {
        if let (Ask::Exists, true, Some(met)) = (self.ask, self.steps.is_empty(), met) {
            return Ok((!met.is_empty()).into());
        }
        let mut read = String::new();
        for (name, _) in &self.reads {
            read.push_str(&row.get(name).unwrap_or(&Value::Null).to_string());
            read.push('\n');
        }
        let told_apart = met.map(|met| {
            if self.is_by_values {
                &met[..met.len().min(1)]
            } else {
                met
            }
        });
        let key = (told_apart.map(<[usize]>::to_vec), read);
        if !known.found.contains_key(&key) {
            memory::check(Dialect::Ppl)?;
            let found = self.found(met, row)?;
            known.kept += met.map_or(1, <[usize]>::len);
            if let Found::Listed(among) = &found {
                known.kept += among.len();
            }
            if known.kept > MOST_KEPT {
                *known = Known::default();
            }
            let answer = self.told(&found, row);
            known.found.insert(key, found);
            return answer;
        }
        self.told(&known.found[&key], row)
    }

    fn found(&self, met: Option<&[usize]>, row: &Row) -> Result<Found, SqlError> {
        let table = self.after(met, row)?;
        Ok(match self.ask {
            Ask::Exists => Found::Told((!table.is_empty()).into()),
            Ask::Value => Found::Told(only(table.rows().into_iter().flatten())?),
            Ask::In(_) => Found::Listed(self.pairs.among(&self.context, &table)?),
        })
    }

    fn told(&self, found: &Found, row: &Row) -> Result<Value, SqlError> {
        Ok(match found {
            Found::Told(value) => value.clone(),
            Found::Listed(among) => among
                .has(&self.pairs.looked_for(&self.context, row)?)
                .into(),
        })
    }
}

impl Table {
    /// The table after `command`, also after an `appendpipe`.
    fn stepped(self, command: &Command, mut found: Vec<Self>) -> Result<Self, SqlError> {
        if let Command::AppendPipe(inner) = command {
            found.push(self.clone().apply(inner)?);
        }
        self.step(command.clone(), found)
    }
}

#[cfg(test)]
mod tests;
