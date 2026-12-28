//! An expression as OpenSearch's plugin writes it in an explanation: `and(>(n, 1), =(k, "a"))` (ADR 0402).

use std::fmt::{self, Display, Formatter};

use super::{
    Aggregate, Case, Expr, Join, Over, Step, Unit, Window, full_text::FullText,
    highlight::Highlight,
};

/// `name(a, b)`.
fn call(f: &mut Formatter, name: impl Display, arguments: &[&dyn Display]) -> fmt::Result {
    write!(f, "{name}(")?;
    listed(f, arguments)?;
    f.write_str(")")
}

fn listed(f: &mut Formatter, items: &[&dyn Display]) -> fmt::Result {
    for (at, item) in items.iter().enumerate() {
        if at > 0 {
            f.write_str(", ")?;
        }
        item.fmt(f)?;
    }
    Ok(())
}

fn each(items: &[Expr]) -> impl Iterator<Item = &dyn Display> {
    items.iter().map(|item| item as &dyn Display)
}

impl Display for Expr {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match self {
            Self::Field(name) => f.write_str(name),
            Self::Literal(value) => write!(f, "{value}"),
            Self::Negate(value) => call(f, "-", &[value]),
            Self::Arith(arith, left, right) => call(f, arith.symbol(), &[left, right]),
            Self::Compare(op, left, right) => call(f, op.symbol(), &[left, right]),
            Self::Join(join, left, right) => call(f, join.name(), &[left, right]),
            Self::Not(value) => call(f, "not", &[value]),
            Self::In(value, list) => {
                write!(f, "in({value}, [")?;
                listed(f, &each(list).collect::<Vec<_>>())?;
                f.write_str("])")
            }
            Self::Between(value, low, high) => call(f, "between", &[value, low, high]),
            Self::Like(value, pattern) => call(f, "like", &[value, pattern]),
            Self::Regexp(value, pattern) => call(f, "regexp", &[value, pattern]),
            Self::IsNull(value) => call(f, "is null", &[value]),
            Self::Case(case) => case.fmt(f),
            Self::Cast(value, kind) => call(f, format_args!("cast_to_{kind}"), &[value]),
            Self::Interval(value, unit) => call(f, "interval", &[value, unit]),
            Self::Call(name, arguments) => call(f, name, &each(arguments).collect::<Vec<_>>()),
            Self::Lambda(names, inner) => match names.as_slice() {
                [name] => write!(f, "{name} -> {inner}"),
                names => write!(f, "({}) -> {inner}", names.join(", ")),
            },
            Self::Span(value, step) => call(f, "span", &[value, step]),
            Self::Aggregate(aggregate) => aggregate.fmt(f),
            Self::Window(window) => window.fmt(f),
            Self::FullText(call) => call.fmt(f),
            Self::Highlight(call) => call.fmt(f),
            Self::Select(_) => f.write_str("subquery()"),
            Self::InSelect(value, _) => write!(f, "in({value}, subquery())"),
            Self::Exists(_) => f.write_str("exists(subquery())"),
            Self::Search(_) => f.write_str("search()"),
        }
    }
}

impl Join {
    fn name(self) -> &'static str {
        match self {
            Self::And => "and",
            Self::Or => "or",
            Self::Xor => "xor",
        }
    }
}

impl Display for Case {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        f.write_str("case")?;
        if let Some(operand) = &self.operand {
            write!(f, " {operand}")?;
        }
        for (when, then) in &self.whens {
            write!(f, " when {when} then {then}")?;
        }
        if let Some(otherwise) = &self.otherwise {
            write!(f, " else {otherwise}")?;
        }
        f.write_str(" end")
    }
}

impl Display for Window {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match &self.function {
            Over::RowNumber => f.write_str("row_number()")?,
            Over::Rank => f.write_str("rank()")?,
            Over::DenseRank => f.write_str("dense_rank()")?,
            Over::Aggregate(aggregate) => aggregate.fmt(f)?,
        }
        f.write_str(" over()")
    }
}

impl Display for Aggregate {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        write!(f, "{}(", self.function.name())?;
        if self.distinct {
            f.write_str("distinct ")?;
        }
        match &self.argument {
            Some(argument) => argument.fmt(f)?,
            None => f.write_str("*")?,
        }
        if let Some(time) = &self.time {
            write!(f, ", {time}")?;
        }
        f.write_str(")")?;
        match &self.filter {
            Some(filter) => write!(f, " filter(where {filter})"),
            None => Ok(()),
        }
    }
}

impl Display for FullText {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        if self.weight.is_some() {
            f.write_str("score(")?;
        }
        write!(f, "{}(", self.name)?;
        if let Some(field) = &self.field {
            write!(f, "{field}, ")?;
        }
        if self.function.has_fields() {
            f.write_str("[")?;
            for (at, (name, weight)) in self.fields.iter().enumerate() {
                f.write_str(if at > 0 { ", " } else { "" })?;
                f.write_str(name)?;
                if let Some(weight) = weight {
                    write!(f, "^{weight}")?;
                }
            }
            f.write_str("], ")?;
        }
        write!(f, "{:?}", self.query)?;
        for (name, value) in &self.options {
            write!(f, ", {name}={value:?}")?;
        }
        match &self.weight {
            Some(weight) => write!(f, "), {weight})"),
            None => f.write_str(")"),
        }
    }
}

impl Display for Highlight {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        write!(f, "highlight({}", self.field)?;
        for (name, value) in &self.tags {
            write!(f, ", {name}={value:?}")?;
        }
        f.write_str(")")
    }
}

impl Display for Unit {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::Microsecond => "microsecond",
            Self::Second => "second",
            Self::Minute => "minute",
            Self::Hour => "hour",
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Quarter => "quarter",
            Self::Year => "year",
        })
    }
}

impl Display for Step {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match &self.unit {
            Some(unit) => write!(f, "{} {unit}", self.size),
            None => write!(f, "{}", self.size),
        }
    }
}

#[cfg(test)]
mod tests;
