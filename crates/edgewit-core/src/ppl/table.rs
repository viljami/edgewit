//! The rows a PPL query's commands run on after its search (ADR 0048, ADR 0050, ADR 0408, ADR 0409): each row's values by column name,
//! the columns shown, and the fields the next command may name.

use serde_json::{Map, Value};

use super::{
    command::{Command, Timewrap},
    field_not_found,
};
use crate::{
    fields,
    mapping::{FieldType, Mappings, Properties},
    sql::{
        SqlError,
        expression::{Bound, Context, Dialect, Expr, bind},
        kind::Kind,
        rows::{self, Column},
    },
};

#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    /// The columns shown, in order.
    pub columns: Vec<Column>,
    /// The fields a command may name: at the source every field, objects and the fields in them; after a command
    /// that picks columns, those columns.
    available: Vec<Column>,
    rows: Vec<Map<String, Value>>,
    /// Whether the rows are in an order a command asked for, which `dedup` keeps.
    ordered: bool,
    /// The tables that may stand before the name of a field.
    aliases: Vec<Alias>,
    /// The objects of `spath`, whose values are read by their names.
    extracted: Vec<String>,
    /// The `timewrap` whose periods are still in rows of their own.
    wrapped: Option<Timewrap>,
}

/// `l` of `l.a`.
#[derive(Debug, Clone, PartialEq)]
struct Alias {
    name: String,
    /// What each field is called in the table, and among the rows.
    fields: Vec<(String, String)>,
}

mod among;
mod beside;
mod bin;
mod convert;
mod each;
mod extract;
mod graph;
mod join;
mod learn;
mod lists;
mod lookup;
mod meet;
mod names;
mod order;
pub(in crate::ppl) mod patterns;
mod pivot;
mod reduce;
mod series;
mod spath;
mod stream;
mod together;
pub mod within;
mod wrap;

pub use learn::Group;
use lists::Expansion;

fn column(name: String, kind: impl Into<Kind>) -> Column {
    Column::plain(name, kind)
}

impl Table {
    /// The rows of the hits' sources: the top-level fields shown, in the plugin's `HashMap` order.
    #[must_use]
    pub fn of_sources(mappings: &Mappings, sources: &[Value]) -> Self {
        let mut names = Vec::new();
        nested(&mappings.properties, "", rows::every(mappings), &mut names);
        names.extend([fields::ID, fields::INDEX, rows::SCORE].map(str::to_owned));
        let available: Vec<Column> = names
            .into_iter()
            .filter_map(|name| Column::of_field(name, mappings))
            .collect();
        let columns = rows::every(mappings)
            .into_iter()
            .filter_map(|name| Column::of_field(name, mappings))
            .collect();
        let rows = sources
            .iter()
            .map(|source| {
                available
                    .iter()
                    .filter_map(|field| {
                        let value = rows::first_at(source, &field.path)?;
                        Some((field.name.clone(), rows::cell(&field.kind, value)))
                    })
                    .collect()
            })
            .collect();
        Self {
            columns,
            available,
            rows,
            ordered: false,
            aliases: Vec::new(),
            extracted: Vec::new(),
            wrapped: None,
        }
    }

    /// The rows of `stats`: each column under its alias or name.
    #[must_use]
    pub fn of_groups(columns: Vec<Column>, groups: Vec<Vec<Value>>) -> Self {
        let mut named: Vec<Column> = Vec::new();
        for shown in columns {
            let name = shown.alias.unwrap_or(shown.name);
            let name = free(&name, &named);
            named.push(column(name, shown.kind));
        }
        let columns = named;
        let rows = groups
            .into_iter()
            .map(|values| {
                columns
                    .iter()
                    .map(|shown| shown.name.clone())
                    .zip(values)
                    .collect()
            })
            .collect();
        Self {
            available: columns.clone(),
            columns,
            rows,
            ordered: true,
            aliases: Vec::new(),
            extracted: Vec::new(),
            wrapped: None,
        }
    }

    /// The table after `commands`.
    ///
    /// # Errors
    ///
    /// A field the rows do not have, and a value that cannot be computed.
    pub fn apply(mut self, commands: &[Command]) -> Result<Self, SqlError> {
        for command in commands {
            self = self.step(command.clone(), Vec::new())?;
        }
        Ok(self)
    }

    /// The table after `command`, which brings the rows `found` of its searches, or of its commands for an `appendpipe`.
    ///
    /// # Errors
    ///
    /// Those of [`Table::apply`], columns that do not go together, and more rows than the node has memory for.
    pub fn step(self, command: Command, found: Vec<Self>) -> Result<Self, SqlError> {
        let mut table = if found.is_empty() {
            self
        } else {
            self.finished()
        };
        let found = found.into_iter().map(Self::finished).collect();
        table.read_below(&command);
        table.renamed_step(command, found)
    }

    fn renamed_step(self, command: Command, found: Vec<Self>) -> Result<Self, SqlError> {
        if self.aliases.is_empty() {
            return self.run(&command, found);
        }
        let known = command.known(&|name| self.known(name));
        self.run(&known, found)
    }

    /// The table, before whose fields' names `name` may stand.
    #[must_use]
    pub fn called(mut self, name: &str) -> Self {
        let fields = self.own_names();
        let name = name.to_owned();
        self.aliases.insert(0, Alias { name, fields });
        self
    }

    /// The field that `name` names with a table before it: the last one's that has it.
    fn known(&self, name: &str) -> Option<String> {
        if self.has(name) {
            return None;
        }
        self.aliases.iter().rev().find_map(|alias| {
            let own = name.strip_prefix(&alias.name)?.strip_prefix('.')?;
            let (_, found) = alias.fields.iter().find(|(field, _)| field == own)?;
            Some(found.clone()).filter(|found| self.has(found))
        })
    }

    fn field(&self, name: &str) -> Result<Column, SqlError> {
        self.available
            .iter()
            .find(|field| field.name == name)
            .cloned()
            .ok_or_else(|| field_not_found(name))
    }

    /// Shows the field `name` last, also where it was shown before, with values of the type `kind`.
    fn set(&mut self, name: &str, kind: impl Into<Kind>) {
        let kind = kind.into();
        for fields in [&mut self.columns, &mut self.available] {
            fields.retain(|shown| shown.name != name);
            fields.push(column(name.to_owned(), kind.clone()));
        }
    }

    /// Gives the field `name` the type `kind`, where it is.
    fn retype(&mut self, name: &str, kind: &Kind) {
        for shown in self.columns.iter_mut().chain(&mut self.available) {
            if shown.name == name {
                shown.kind.clone_from(kind);
            }
        }
    }

    /// A new last column with a value for each row, under a name of its own.
    fn add(&mut self, name: &str, kind: impl Into<Kind>, values: Vec<Value>) {
        let name = free(name, &self.available);
        for (row, value) in self.rows.iter_mut().zip(values) {
            row.insert(name.clone(), value);
        }
        self.set(&name, kind);
    }

    /// `expr` on the fields a command may name.
    fn bound(&self, expr: &Expr) -> Result<Bound, SqlError> {
        bind(expr, Dialect::Ppl, &|field| {
            self.field(field).map(|found| found.kind)
        })
    }

    fn run(mut self, command: &Command, found: Vec<Self>) -> Result<Self, SqlError> {
        match command {
            Command::Where(condition) => {
                let bound = self.bound(condition)?;
                let context = Context::new(Dialect::Ppl);
                let mut kept = Vec::new();
                for row in self.rows {
                    let field = |field: &str| row.get(field).cloned().unwrap_or(Value::Null);
                    if bound.is_met(&context, &field)? {
                        kept.push(row);
                    }
                }
                self.rows = kept;
            }
            Command::Fields {
                exclude: false,
                names,
            } => return self.keep(names),
            Command::Fields { names, .. } => return self.drop(names),
            Command::Sort(order) => return self.sort(order),
            Command::Reverse => return self.reverse(),
            Command::Head { count, from } => {
                let skip = usize::try_from(*from).unwrap_or(usize::MAX);
                let take = usize::try_from(*count).unwrap_or(usize::MAX);
                self.rows = self.rows.into_iter().skip(skip).take(take).collect();
            }
            Command::Rename(pairs) => return self.rename(pairs),
            Command::Stats(select) => return self.stats(select),
            Command::Eventstats(select) => return self.eventstats(select),
            Command::Streamstats(stream) => return self.streamstats(stream),
            Command::Bin(bin) => return self.bin(bin),
            Command::Pivot(pivot) => return self.pivot(pivot),
            Command::Expand {
                field,
                name,
                most,
                is_lenient,
            } => {
                return self.expand(&Expansion {
                    field,
                    name,
                    most: *most,
                    is_lenient: *is_lenient,
                });
            }
            Command::Combine(field) => return self.combine(field),
            Command::Lines(field) => return self.lines(field),
            Command::Eval(assignments) => return self.eval(assignments),
            Command::Convert(convert) => return self.converted(convert),
            Command::Patterns(patterns) => return self.patterns(patterns),
            Command::Learn(learn) => return self.learned(learn),
            Command::Spath { input, output } => return self.spath(input, output),
            Command::Foreach(foreach) => return self.foreach(foreach),
            Command::Series(series) => return self.series(series),
            Command::Timewrap(wrap) => return self.wrap(wrap),
            Command::Make(made) => {
                return Ok(Self::of_groups(made.columns.clone(), made.rows.clone()));
            }
            Command::Dedup {
                count,
                fields,
                keepempty,
                consecutive,
            } => return self.dedup(*count, fields, *keepempty, *consecutive),
            Command::Top {
                rare,
                count,
                fields,
                by,
            } => return self.top(*rare, *count, fields, by),
            Command::Regex {
                field,
                pattern,
                is_kept,
            } => return self.matching(field, pattern, *is_kept),
            Command::Parse {
                source,
                pattern,
                is_grok,
            } => return self.parsed(source, pattern, *is_grok),
            Command::Rex(rex) => return self.rex(rex),
            Command::Replace { pairs, fields } => return self.replaced(pairs, fields),
            Command::Fillnull(fill) => return self.fillnull(fill),
            Command::Trendline { sort, trends } => {
                let table = match sort {
                    Some(order) => self.sort(std::slice::from_ref(order))?,
                    None => self,
                };
                return table.trendline(trends);
            }
            Command::Totals(totals) => return Ok(self.totals(totals)),
            Command::Flatten { field, aliases } => return self.flatten(field, aliases.as_deref()),
            Command::Transpose { rows, column } => return self.transpose(*rows, column),
            command => return self.together(command, found),
        }
        Ok(self)
    }

    /// The rows' values in the columns' order.
    #[must_use]
    pub fn rows(&self) -> Vec<Vec<Value>> {
        self.rows
            .iter()
            .map(|row| {
                self.columns
                    .iter()
                    .map(|shown| row.get(&shown.name).cloned().unwrap_or(Value::Null))
                    .collect()
            })
            .collect()
    }
}

/// Adds `names`, of `properties` below `prefix`, and after each object the names in it to `out`.
fn nested(properties: &Properties, prefix: &str, names: Vec<String>, out: &mut Vec<String>) {
    for name in names {
        let path = format!("{prefix}{name}");
        out.push(path.clone());
        if let Some(FieldType::Object(inner)) = properties.get(&name) {
            let names = rows::hash_order(inner.keys().cloned().collect());
            nested(inner, &format!("{path}."), names, out);
        }
    }
}

/// `name`, or where one of `taken` has it, the first of `name0`, `name1` that none has.
fn free(name: &str, taken: &[Column]) -> String {
    let is_free = |name: &String| taken.iter().all(|other| other.name != *name);
    let mut numbered = (0..).map(|number| format!("{name}{number}"));
    Some(name.to_owned())
        .filter(is_free)
        .or_else(|| numbered.find(is_free))
        .unwrap_or_else(|| name.to_owned())
}

#[cfg(test)]
pub(in crate::ppl) mod tests;
