//! The commands that go through the rows in an order or spread them over columns (ADR 0414): `streamstats`, `chart` and
//! `timechart`.

use super::{Command, Parser, invalid, stats::RATES};
use crate::{
    ppl::command::{Pivot, Split, Stream},
    sql::{
        SqlError,
        expression::{Expr, Function, Step},
        grouped::running::Frame,
        lexer::Token,
        parser::{Column, Columns, Expression, Item, Select},
    },
};

/// The options of a chart, as far as they were read.
#[derive(Debug, Default)]
struct Options {
    limit: Option<(i64, bool)>,
    use_other: Option<bool>,
    use_null: Option<bool>,
    other: Option<String>,
    null: Option<String>,
    span: Option<Step>,
    time: Option<String>,
}

/// Keeps the `value` of the option `name`, which stands once.
fn put<T>(option: &mut Option<T>, name: &str, value: T) -> Result<(), SqlError> {
    if option.is_some() {
        return Err(invalid(format!("Duplicate {name} parameter")));
    }
    *option = Some(value);
    Ok(())
}

impl Parser {
    /// The options of `streamstats` in any order, then aggregates and groups as those of `stats`.
    pub(super) fn streamstats(&mut self) -> Result<Command, SqlError> {
        let (mut is_nullable, mut is_current, mut is_global) = (None, None, None);
        let mut window = None;
        let (mut before, mut after) = (None, None);
        // Of an option that stands twice, the first one counts.
        loop {
            if self.option("bucket_nullable")? {
                is_nullable = is_nullable.or(Some(self.flag()?));
            } else if self.option("current")? {
                is_current = is_current.or(Some(self.flag()?));
            } else if self.option("global")? {
                is_global = is_global.or(Some(self.flag()?));
            } else if self.option("window")? {
                window = window.or(Some(self.whole()?));
            } else if self.option("reset_before")? {
                before = before.or(Some(self.expression()?));
            } else if self.option("reset_after")? {
                after = after.or(Some(self.expression()?));
            } else {
                break;
            }
        }
        let window = window.unwrap_or(0);
        let window = usize::try_from(window)
            .map_err(|_| invalid(format!("Window size must be >= 0, but got: {window}")))?;
        let columns = self.list(Self::windowed)?;
        Ok(Command::Streamstats(Box::new(Stream {
            select: self.groups(columns, is_nullable.unwrap_or(true))?,
            frame: Frame {
                is_current: is_current.unwrap_or(true),
                window: Some(window).filter(|window| *window > 0),
                is_global: is_global.unwrap_or(true),
            },
            before,
            after,
        })))
    }

    /// The commands that a `chart` or a `timechart` is of: a `stats`, and what is made of its rows. `None` for another
    /// command.
    pub(super) fn charted(&mut self) -> Option<Result<Vec<Command>, SqlError>> {
        if self.take_keyword("chart") {
            return Some(self.chart());
        }
        self.take_keyword("timechart").then(|| self.timechart())
    }

    /// `[limit=[top|bottom]10] [useother=true] [usenull=true] [otherstr='OTHER'] [nullstr='NULL'] <aggregate>
    /// [by <row> [<column>] | over <row> [by <column>]]`, whose options may also come last.
    fn chart(&mut self) -> Result<Vec<Command>, SqlError> {
        let mut options = Options::default();
        while self.chart_option(&mut options)? || self.text_option(&mut options)? {}
        let value = self.aggregate()?;
        let mut row = None;
        let mut column = None;
        if self.take_keyword("over") {
            row = Some(self.name()?);
            if self.take_keyword("by") {
                column = Some(self.name()?);
            }
        } else if self.take_keyword("by") {
            row = Some(self.name()?);
            let is_option = matches!(self.tokens.get(self.at + 1), Some((Token::Symbol("="), _)));
            if self.take_symbol(",") || !self.is_done() && !is_option {
                column = Some(self.name()?);
            }
        }
        while self.chart_option(&mut options)? || self.text_option(&mut options)? {}
        let row = row.map(|name| Column {
            item: Item::Field(name),
            alias: None,
        });
        Ok(commands(row, (value, None), column, options))
    }

    /// `[timefield=@timestamp] [span=1m] [limit=10] [useother=true] <aggregate> [by <column>]`, whose options may also come
    /// last.
    fn timechart(&mut self) -> Result<Vec<Command>, SqlError> {
        let mut options = Options::default();
        while self.chart_option(&mut options)? || self.time_option(&mut options)? {}
        let rate = RATES.iter().find(|(name, _)| self.is_call(name));
        let (value, seconds) = match rate {
            Some((_, seconds)) => (self.rate()?, Some(*seconds)),
            None => (self.aggregate()?, None),
        };
        let column = if self.take_keyword("by") {
            Some(self.name()?)
        } else {
            None
        };
        while self.chart_option(&mut options)? || self.time_option(&mut options)? {}
        let time = options.time.take();
        let time = time.unwrap_or_else(|| "@timestamp".to_owned());
        let minute = || Step::read("1m");
        let Some(step) = options.span.take().or_else(minute) else {
            return Err(self.unexpected());
        };
        if seconds.is_some() && step.unit.is_none() {
            return Err(invalid("A rate needs a span with a unit"));
        }
        let row = Column {
            item: Item::Expression(Expression {
                expr: Expr::Span(Box::new(Expr::Field(time.clone())), step.clone()),
                name: time,
            }),
            alias: None,
        };
        let rate = seconds.map(|seconds| (seconds, step));
        Ok(commands(Some(row), (value, rate), column, options))
    }

    /// `per_second(n)` and its like: the sum, under the name as written whatever its alias.
    fn rate(&mut self) -> Result<Column, SqlError> {
        let start = self.at;
        self.at += 2;
        let argument = self.expression()?;
        self.symbol(")")?;
        let name = self.written(start);
        let sum = crate::sql::expression::Aggregate {
            function: Function::Sum,
            argument: Some(argument),
            distinct: false,
            filter: None,
            time: None,
        };
        let mut column = self.named(sum.into(), name)?;
        column.alias = None;
        Ok(column)
    }

    /// Reads an option of both charts, `false` where none stands here.
    fn chart_option(&mut self, options: &mut Options) -> Result<bool, SqlError> {
        if self.option("limit")? {
            put(&mut options.limit, "limit", self.limit()?)?;
        } else if self.option("useother")? {
            put(&mut options.use_other, "useother", self.flag()?)?;
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    fn text_option(&mut self, options: &mut Options) -> Result<bool, SqlError> {
        if self.option("usenull")? {
            put(&mut options.use_null, "usenull", self.flag()?)?;
        } else if self.option("otherstr")? {
            put(&mut options.other, "otherstr", self.text()?)?;
        } else if self.option("nullstr")? {
            put(&mut options.null, "nullstr", self.text()?)?;
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    fn time_option(&mut self, options: &mut Options) -> Result<bool, SqlError> {
        if self.option("span")? {
            put(&mut options.span, "span", self.step()?.0)?;
        } else if self.option("timefield")? {
            put(&mut options.time, "timefield", self.name()?)?;
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    /// `10`, `top10` or `bottom10`: how many columns, and whether they are the last ones.
    fn limit(&mut self) -> Result<(i64, bool), SqlError> {
        if let Some((Token::Name(word), _)) = self.tokens.get(self.at) {
            let word = word.to_ascii_lowercase();
            for (side, is_bottom) in [("top", false), ("bottom", true)] {
                let count = word.strip_prefix(side).and_then(|count| count.parse().ok());
                if let Some(count) = count {
                    self.at += 1;
                    return Ok((count, is_bottom));
                }
            }
        }
        Ok((self.whole()?, false))
    }
}

/// The `stats` of `value` by `row` and `column`, and what makes a chart of its rows. Rows without a `row` are left out.
fn commands(
    row: Option<Column>,
    (value, rate): (Column, Option<(f64, Step)>),
    column: Option<String>,
    options: Options,
) -> Vec<Command> {
    let there = |expr: Expr| Expr::Not(Box::new(Expr::IsNull(Box::new(expr))));
    let mut commands = Vec::new();
    let mut function = Function::Sum;
    if let Expr::Aggregate(aggregate) = value.item.expr() {
        function = aggregate.function;
        // Rows without a value make no point.
        commands.extend(aggregate.argument.map(|of| Command::Where(there(of))));
    }
    let (limit, is_bottom) = options.limit.unwrap_or((10, false));
    let use_other = options.use_other.unwrap_or(true);
    let split = column.is_some().then(|| Split {
        function,
        limit,
        is_bottom,
        other: use_other.then(|| options.other.unwrap_or_else(|| "OTHER".to_owned())),
        null: (use_other && options.use_null.unwrap_or(true))
            .then(|| options.null.unwrap_or_else(|| "NULL".to_owned())),
    });
    let having = row.as_ref().map(|row| there(row.item.expr()));
    let keys: Vec<Column> = row
        .into_iter()
        .chain(column.map(|name| Column {
            item: Item::Field(name),
            alias: None,
        }))
        .collect();
    let group = keys.iter().map(|key| key.item.expr()).collect();
    let stats = Command::Stats(Box::new(Select {
        columns: Columns::Named(keys.into_iter().chain([value]).collect()),
        group,
        having,
        ..Select::default()
    }));
    commands.push(stats);
    if split.is_some() || rate.is_some() {
        commands.push(Command::Pivot(Pivot { split, rate }));
    }
    commands
}

#[cfg(test)]
mod tests;
