//! The conditions of a `where` right after a metric.

use serde_json::Value;

use super::{TIME, VALUE, not_there};
use crate::{
    mapping::Mappings,
    sql::{
        SqlError,
        expression::{Context, Dialect, Expr, Join},
        parser::Op,
        rows::Computed,
    },
};

/// What the conditions say.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Found {
    /// The seconds between which a value is.
    pub start: Option<i64>,
    pub end: Option<i64>,
    /// The labels that are asked to be something.
    pub labels: Vec<(String, String)>,
    /// What only the rows tell.
    pub left: Vec<Expr>,
}

impl Found {
    /// Adds `condition`, all of which has to be met.
    pub fn add(&mut self, condition: &Expr) -> Result<(), SqlError> {
        let (op, field, value) = match condition {
            Expr::Join(Join::And, left, right) => {
                self.add(left)?;
                return self.add(right);
            }
            Expr::Compare(op, left, right) => match (left.as_ref(), right.as_ref()) {
                (Expr::Field(field), value) => (*op, field, value),
                (value, Expr::Field(field)) => (op.flipped(), field, value),
                _ => return self.leave(condition),
            },
            _ => return self.leave(condition),
        };
        let mut read = Vec::new();
        value.fields(&mut read);
        if !read.is_empty() {
            return self.leave(condition);
        }
        match (op, field.as_str()) {
            (Op::Gt | Op::Ge, TIME) => {
                let second = second(value)?;
                self.start = Some(self.start.map_or(second, |start| start.max(second)));
            }
            (Op::Lt | Op::Le, TIME) => {
                let second = second(value)?;
                self.end = Some(self.end.map_or(second, |end| end.min(second)));
            }
            (Op::Eq, label) if label != TIME && label != VALUE => match constant(value)? {
                Value::String(text) => self.labels.push((label.to_owned(), text)),
                _ => return self.leave(condition),
            },
            _ => return self.leave(condition),
        }
        Ok(())
    }

    /// What is left for the rows and Prometheus would have to know before it puts them in groups. A value that is not there is
    /// not in a group either way.
    pub fn in_the_way(&self) -> Option<&Expr> {
        self.left.iter().find(|condition| {
            let mut read = Vec::new();
            condition.fields(&mut read);
            !is_there(condition) || read.iter().any(|field| *field != VALUE)
        })
    }

    /// Leaves `condition` for the rows. Those of the last hour are the wrong ones when it is about the
    /// time, unless that is only there.
    fn leave(&mut self, condition: &Expr) -> Result<(), SqlError> {
        let mut read = Vec::new();
        condition.fields(&mut read);
        if read.iter().any(|field| *field == TIME) {
            if is_there(condition) {
                return Ok(());
            }
            return Err(not_there(&format!("{} of {TIME}", named(condition))));
        }
        self.left.push(condition.clone());
        Ok(())
    }
}

/// Whether `condition` is that a field is there.
fn is_there(condition: &Expr) -> bool {
    match condition {
        Expr::Not(of) => matches!(**of, Expr::IsNull(_)),
        Expr::Call(name, _) => name == "isnotnull",
        _ => false,
    }
}

/// How an error calls the operator of `condition`.
pub(super) fn named(condition: &Expr) -> String {
    match condition {
        Expr::Compare(op, ..) => op.symbol().to_owned(),
        Expr::Join(Join::Or, ..) => "or".to_owned(),
        Expr::Not(_) => "not".to_owned(),
        Expr::Like(..) => "like".to_owned(),
        Expr::In(..) => "in".to_owned(),
        Expr::Call(name, _) => name.clone(),
        other => other.to_string(),
    }
}

/// The value of `expr`, which reads no field.
fn constant(expr: &Expr) -> Result<Value, SqlError> {
    let none = Mappings::default();
    Computed::new(expr, &none, Dialect::Ppl)?.value(&Value::Null, &Context::new(Dialect::Ppl))
}

/// The second that `expr` is a time in.
fn second(expr: &Expr) -> Result<i64, SqlError> {
    let time = Expr::Cast(Box::new(expr.clone()), "timestamp".to_owned());
    let seconds = constant(&Expr::Call("unix_timestamp".to_owned(), vec![time]))?;
    let whole = seconds
        .as_f64()
        .map(|seconds| format!("{:.0}", seconds.floor()));
    whole
        .and_then(|whole| whole.parse().ok())
        .ok_or_else(|| not_there(&format!("the time [{expr}]")))
}

#[cfg(test)]
mod tests;
