//! Dates moved by an interval, days or a time of day, and the time between two dates.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/functions/#date-and-time>

use jiff::{SignedDuration, civil::Time};

use super::{
    super::{
        Unit,
        eval::{Bad, Context},
        moment::day_number,
        signature::{Function, Gives},
        value::Val,
    },
    parts,
};

const MOVED: &str = "{[DATE,INTERVAL],[TIMESTAMP,INTERVAL],[TIME,INTERVAL]}";
const DAYS: &str = "{[DATE,INTERVAL],[TIMESTAMP,INTERVAL],[TIME,INTERVAL],[DATE,LONG],[TIMESTAMP,LONG],[TIME,LONG]}";
const PAIRS: &str = "{[DATE,DATE],[DATE,TIME],[TIME,DATE],[TIME,TIME],[TIMESTAMP,DATE],[DATE,TIMESTAMP],\
                     [TIMESTAMP,TIMESTAMP],[TIMESTAMP,TIME],[TIME,TIMESTAMP]}";
const TIMES: &str = "{[TIME,TIME],[TIME,DATE],[TIME,TIMESTAMP],[DATE,TIME],[DATE,DATE],[DATE,TIMESTAMP],\
                     [TIMESTAMP,TIME],[TIMESTAMP,DATE],[TIMESTAMP,TIMESTAMP]}";
const COUNTED: &str = "{[STRING,LONG,TIMESTAMP]}";
const BETWEEN: &str = "{[STRING,TIMESTAMP,TIMESTAMP]}";

pub const FUNCTIONS: &[Function] = &[
    Function::new(&["date_add"], MOVED, Gives::Timestamp, |context, args| {
        later(context, args, 1)
    }),
    Function::new(&["date_sub"], MOVED, Gives::Timestamp, |context, args| {
        later(context, args, -1)
    }),
    Function::new(&["adddate"], DAYS, Gives::Moved, |context, args| {
        later(context, args, 1)
    }),
    Function::new(&["subdate"], DAYS, Gives::Moved, |context, args| {
        later(context, args, -1)
    }),
    Function::new(&["addtime"], TIMES, Gives::Clocked, |context, args| {
        clocked(context, args, |time| time)
    }),
    Function::new(&["subtime"], TIMES, Gives::Clocked, |context, args| {
        clocked(context, args, |time| -time)
    }),
    Function::new(&["timediff"], "{[TIME,TIME]}", Gives::Time, |_, args| {
        let (left, right) = (Context::time(&args[0])?, Context::time(&args[1])?);
        Ok(Time::midnight()
            .wrapping_add(right.duration_until(left))
            .into())
    }),
    Function::new(&["datediff"], PAIRS, Gives::Long, |context, args| {
        Ok((day_number(context.date(&args[0])?) - day_number(context.date(&args[1])?)).into())
    }),
    Function::new(
        &["timestampadd"],
        COUNTED,
        Gives::Timestamp,
        |context, args| {
            let unit = unit(&args[0])?;
            let count = args[1].whole().unwrap_or_default();
            Ok(unit.after(context.stamp(&args[2])?, count).into())
        },
    ),
    Function::new(&["timestampdiff"], BETWEEN, Gives::Long, |context, args| {
        Ok(unit(&args[0])?
            .between(context.stamp(&args[1])?, context.stamp(&args[2])?)
            .into())
    }),
];

fn unit(name: &Val) -> Result<Unit, Bad> {
    let name = name.text();
    Unit::named(&name).ok_or_else(|| parts::unknown(&name))
}

/// The date moved by an interval or by days, forward with `sign` 1 and back with -1: days keep a date a date.
fn later(context: &Context, args: &[Val], sign: i64) -> Result<Val, Bad> {
    let (count, unit) = match &args[1] {
        Val::Interval(count, unit) => (*count, *unit),
        days => (days.whole().unwrap_or_default(), Unit::Day),
    };
    let start = context.stamp(&args[0])?;
    let moved = count
        .checked_mul(sign)
        .and_then(|count| unit.after(start, count));
    Ok(match (&args[0], &args[1], moved) {
        (Val::Date(_), Val::Whole(_), Some(moved)) => moved.date().into(),
        (_, _, moved) => moved.into(),
    })
}

/// The first value moved by the time of day of the second, a time past midnight as often as it takes.
fn clocked(
    context: &Context,
    args: &[Val],
    signed: impl Fn(SignedDuration) -> SignedDuration,
) -> Result<Val, Bad> {
    let length = signed(Time::midnight().duration_until(Context::time(&args[1])?));
    Ok(match &args[0] {
        Val::Time(time) => time.wrapping_add(length).into(),
        other => context.stamp(other)?.checked_add(length).ok().into(),
    })
}

#[cfg(test)]
mod tests;
