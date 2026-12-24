//! How fine an expression reads a time: `year(ts)` is the same for all of a day.

use super::{Expr, Unit};

/// The shortest unit that tells values of the field `name` apart in `expr`. `None` where any difference may.
#[must_use]
pub fn finest_unit(expr: &Expr, name: &str) -> Option<Unit> {
    let is_field = |part: &Expr| matches!(part, Expr::Field(field) if field == name);
    match expr {
        Expr::Field(_) => (!is_field(expr)).then_some(Unit::Year),
        Expr::Call(function, args) if args.first().is_some_and(is_field) => {
            let rest = args.iter().skip(1).map(|arg| finest_unit(arg, name));
            let own = of_function(function, args.get(1))?;
            Some(least(rest)?.min(own))
        }
        Expr::Span(inner, step) if is_field(inner) => step.unit.map(|unit| unit.min(Unit::Day)),
        Expr::Cast(inner, kind) if is_field(inner) && kind == "date" => Some(Unit::Day),
        _ => least(expr.inner().into_iter().map(|part| finest_unit(part, name))),
    }
}

/// The shortest of `units`; `None` where one is not known.
fn least(mut units: impl Iterator<Item = Option<Unit>>) -> Option<Unit> {
    units.try_fold(Unit::Year, |least, unit| Some(least.min(unit?)))
}

fn of_function(name: &str, second: Option<&Expr>) -> Option<Unit> {
    Some(match name {
        "year" | "quarter" | "month" | "month_of_year" | "monthname" | "week" | "week_of_year"
        | "weekofyear" | "yearweek" | "day" | "dayofmonth" | "day_of_month" | "dayofweek"
        | "day_of_week" | "weekday" | "dayname" | "dayofyear" | "day_of_year" | "date"
        | "last_day" | "to_days" => Unit::Day,
        "hour" | "hour_of_day" => Unit::Hour,
        "minute" | "minute_of_hour" | "minute_of_day" => Unit::Minute,
        "second" | "second_of_minute" => Unit::Second,
        "date_format" => {
            let Some(Expr::Literal(serde_json::Value::String(pattern))) = second else {
                return None;
            };
            of_pattern(pattern)?
        }
        _ => return None,
    })
}

/// The shortest unit that a pattern such as `%Y-%m` shows.
fn of_pattern(pattern: &str) -> Option<Unit> {
    let mut parts = pattern.split('%');
    parts.next();
    let units = parts.map(|part| match part.chars().next() {
        Some('S' | 's' | 'T' | 'r') => Unit::Second,
        Some('i') => Unit::Minute,
        Some('H' | 'h' | 'I' | 'k' | 'l' | 'p') => Unit::Hour,
        Some('f') => Unit::Microsecond,
        _ => Unit::Day,
    });
    units.min()
}

#[cfg(test)]
mod tests;
