//! The value of a bound expression on a row: `NULL` in, `NULL` out; whole numbers stay whole, and a division by zero
//! is `NULL`.

use std::cmp::Ordering;

use jiff::civil::DateTime;
use serde_json::Value;

use super::{
    Arith, Dialect, Join, Key,
    bind::{Bound, Node},
    conditions, convert, highlight,
    value::Val,
};
use crate::{
    mapping::FieldType,
    sql::{SqlError, parser::Op, rows},
};

/// What every row of a statement is evaluated with.
#[derive(Debug, Clone, Copy)]
pub struct Context {
    pub dialect: Dialect,
    /// The time the statement runs at, in UTC.
    pub now: DateTime,
}

impl Context {
    /// The context of a statement in `dialect` that runs now.
    #[must_use]
    pub fn new(dialect: Dialect) -> Self {
        Self {
            dialect,
            now: jiff::tz::TimeZone::UTC.to_datetime(jiff::Timestamp::now()),
        }
    }
}

/// Why a value could not be computed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bad {
    pub kind: &'static str,
    pub message: String,
}

impl Bad {
    pub fn evaluation(message: String) -> Self {
        Self {
            kind: "ExpressionEvaluationException",
            message,
        }
    }

    /// The error as `dialect` answers it.
    pub fn error(self, dialect: Dialect) -> SqlError {
        let reason = match dialect {
            Dialect::Sql => "Invalid SQL query".to_owned(),
            Dialect::Ppl => self.message.clone(),
        };
        SqlError {
            status: 400,
            kind: self.kind.to_owned(),
            reason,
            details: self.message,
        }
    }
}

impl Bound {
    /// The value on the row `field` reads, as the row of a column of this expression has it.
    ///
    /// # Errors
    ///
    /// Text that does not read as the date or number a function takes, or a whole number past 64 bits.
    pub fn evaluate(
        &self,
        context: &Context,
        field: &dyn Fn(&str) -> Value,
    ) -> Result<Value, SqlError> {
        match self.value(context, field) {
            // PPL shows a whole number of a column of fractions with one, SQL as it is.
            Ok(Val::Whole(whole))
                if context.dialect == Dialect::Ppl && self.kind.rank() > Some(3) =>
            {
                Ok(Val::Whole(whole).number().into())
            }
            Ok(value) => Ok(value.json(&self.kind)),
            Err(bad) => Err(bad.error(context.dialect)),
        }
    }

    /// Whether the row that `field` reads meets the expression, as a `WHERE` asks. `NULL` is not met, and in SQL its
    /// `NOT` is, as in OpenSearch, where a condition is a filter.
    ///
    /// # Errors
    ///
    /// Those of [`Bound::evaluate`].
    pub fn is_met(
        &self,
        context: &Context,
        field: &dyn Fn(&str) -> Value,
    ) -> Result<bool, SqlError> {
        let of = |inner: &Self| inner.is_met(context, field);
        match &self.node {
            Node::Join(Join::And, left, right) => Ok(of(left)? && of(right)?),
            Node::Join(Join::Or, left, right) => Ok(of(left)? || of(right)?),
            Node::Not(inner) if context.dialect == Dialect::Sql => Ok(!of(inner)?),
            _ => match self.value(context, field) {
                // `REGEXP` is 1 or 0 in SQL.
                Ok(value) => Ok(matches!(value, Val::Bool(true) | Val::Whole(1))),
                Err(bad) => Err(bad.error(context.dialect)),
            },
        }
    }

    pub(super) fn value(
        &self,
        context: &Context,
        field: &dyn Fn(&str) -> Value,
    ) -> Result<Val, Bad> {
        let of = |inner: &Self| inner.value(context, field);
        Ok(match &self.node {
            Node::Field(name) => Val::read(&self.kind, field(name)),
            Node::Highlight(name) => {
                Val::read(&self.kind, highlight::parts(name, field(rows::HIGHLIGHTED)))
            }
            Node::Constant(value) => value.clone(),
            Node::Negate(inner) => match of(inner)? {
                Val::Whole(whole) => whole.checked_neg().ok_or_else(|| overflow("long"))?.into(),
                Val::Real(real) => Val::Real(-real),
                _ => Val::Null,
            },
            Node::Arith(op, left, right) => match arith(*op, &of(left)?, &of(right)?)? {
                Val::Whole(whole)
                    if self.kind == FieldType::Integer && i32::try_from(whole).is_err() =>
                {
                    return Err(overflow("integer"));
                }
                value => value,
            },
            Node::Compare(op, left, right) => holds(*op, &of(left)?, &of(right)?),
            Node::Join(join, left, right) => {
                let left = truth(&of(left)?);
                match (join, left) {
                    (Join::And, Some(false)) | (Join::Or, Some(true)) => left.into(),
                    _ => joined(*join, left, truth(&of(right)?)).into(),
                }
            }
            Node::Not(inner) => truth(&of(inner)?).map(|value| !value).into(),
            Node::IsNull(inner) => of(inner)?.is_null().into(),
            Node::Any(inners) => {
                let mut found = Some(false);
                for inner in inners {
                    match truth(&of(inner)?) {
                        Some(true) => return Ok(true.into()),
                        Some(false) => {}
                        None => found = None,
                    }
                }
                found.into()
            }
            Node::Among(value, keys, has_null) => match Key::of(of(value)?) {
                Some(key) if keys.contains(&key) => Some(true),
                Some(_) if !has_null => Some(false),
                _ => None,
            }
            .into(),
            Node::Like(text, pattern) => match (of(text)?, of(pattern)?) {
                (Val::Text(text), Val::Text(pattern)) => conditions::like(&text, &pattern).into(),
                _ => Val::Null,
            },
            Node::Regexp(text, pattern) => match of(text)? {
                Val::Text(text) => pattern.is_met(&text),
                _ => Val::Null,
            },
            Node::Case(whens, otherwise) => {
                for (when, then) in whens {
                    if truth(&of(when)?) == Some(true) {
                        return of(then);
                    }
                }
                of(otherwise)?
            }
            Node::First(inners) => {
                for inner in inners {
                    let value = of(inner)?;
                    if !value.is_null() {
                        return Ok(value);
                    }
                }
                Val::Null
            }
            Node::Cast(inner) => convert::cast(context, of(inner)?, &self.kind)?,
            Node::Interval(inner, unit) => match of(inner)? {
                Val::Whole(count) => Val::Interval(count, *unit),
                _ => Val::Null,
            },
            Node::Span(inner, step) => step.start(&of(inner)?),
            Node::Call(run, args) => {
                let args = args.iter().map(of).collect::<Result<Vec<_>, _>>()?;
                if args.iter().any(Val::is_null) {
                    Val::Null
                } else {
                    run(context, &args)?
                }
            }
        })
    }
}

fn truth(value: &Val) -> Option<bool> {
    match value {
        Val::Bool(value) => Some(*value),
        _ => None,
    }
}

/// `left join right` with `None` for `NULL`, where neither side alone decides.
fn joined(join: Join, left: Option<bool>, right: Option<bool>) -> Option<bool> {
    match (join, left, right) {
        (Join::And, _, Some(false)) => Some(false),
        (Join::Or, _, Some(true)) => Some(true),
        (Join::Xor, left, right) => Some(left? != right?),
        (_, left, right) => left.and(right),
    }
}

fn holds(op: Op, left: &Val, right: &Val) -> Val {
    left.compare(right)
        .map(|ordering| op.holds(ordering))
        .into()
}

impl Op {
    /// Whether two values that compare as `ordering` meet the comparison.
    #[must_use]
    pub fn holds(self, ordering: Ordering) -> bool {
        match self {
            Self::Eq => ordering.is_eq(),
            Self::Ne => ordering.is_ne(),
            Self::Lt => ordering.is_lt(),
            Self::Le => ordering.is_le(),
            Self::Gt => ordering.is_gt(),
            Self::Ge => ordering.is_ge(),
        }
    }
}

/// The error of a whole number past what the type `name` holds.
fn overflow(name: &str) -> Bad {
    Bad {
        kind: "ArithmeticException",
        message: format!("{name} overflow"),
    }
}

/// `left op right`, `NULL` where either is no number or for a division by zero.
pub fn arith(op: Arith, left: &Val, right: &Val) -> Result<Val, Bad> {
    if let (Val::Whole(left), Val::Whole(right)) = (left, right) {
        if *right == 0 && matches!(op, Arith::Div | Arith::Rem) {
            return Ok(Val::Null);
        }
        let result = match op {
            Arith::Add => left.checked_add(*right),
            Arith::Sub => left.checked_sub(*right),
            Arith::Mul => left.checked_mul(*right),
            Arith::Div => left.checked_div(*right),
            Arith::Rem => left.checked_rem(*right),
        };
        return result.map(Val::Whole).ok_or_else(|| overflow("long"));
    }
    let (Some(left), Some(right)) = (left.number(), right.number()) else {
        return Ok(Val::Null);
    };
    Ok(Val::real(match op {
        Arith::Add => left + right,
        Arith::Sub => left - right,
        Arith::Mul => left * right,
        Arith::Div => left / right,
        Arith::Rem => left % right,
    }))
}

#[cfg(test)]
mod tests;
