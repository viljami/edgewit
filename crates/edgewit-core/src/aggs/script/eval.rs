//! What a script's expression is worth, with Painless' numbers: integers divide to integers, a `null` has no
//! arithmetic, and only a boolean decides.

use std::{cmp::Ordering, collections::HashMap, sync::Arc};

use super::{
    super::values::{to_f64, to_i64},
    Expr, Lang, Op,
    each::{Budget, Entry},
    path,
};
use crate::{
    aggs::{moving, render::java_double},
    error::ErrorKind,
    json_tree::{Kind, Node},
};

/// A value of a script.
#[derive(Debug, Clone, PartialEq)]
pub enum Val {
    Null,
    Bool(bool),
    Int(i64),
    Num(f64),
    Text(Arc<str>),
    /// An object or a list, which is only good for telling that it is there.
    Whole,
}

/// Why a script stopped: the error under OpenSearch's `script_exception`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// Arithmetic or a comparison with a `null`.
    Null,
    /// A number where a boolean belongs, or the other way round.
    Type,
    /// An integer divided by zero.
    Zero,
    /// The value of a field that the document has none of.
    Empty,
    /// Loops over too many entries.
    Endless,
}

impl Failure {
    /// The error OpenSearch shows as the cause.
    #[must_use]
    pub fn cause(self) -> (ErrorKind, &'static str) {
        match self {
            Self::Null => (
                ErrorKind::NullPointerException,
                "a value in the script is null",
            ),
            Self::Type => (
                ErrorKind::ClassCastException,
                "a value in the script has the wrong type",
            ),
            Self::Zero => (ErrorKind::ArithmeticException, "/ by zero"),
            Self::Empty => (
                ErrorKind::IllegalStateException,
                "A document doesn't have a value for a field! Use doc[<field>].size()==0 to check if a document is \
                 missing a field!",
            ),
            Self::Endless => (
                ErrorKind::IllegalStateException,
                "the loops of the script look at more than 100000 entries",
            ),
        }
    }
}

/// As Java writes it.
impl std::fmt::Display for Val {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Null => f.write_str("null"),
            Self::Bool(value) => write!(f, "{value}"),
            Self::Int(number) => write!(f, "{number}"),
            Self::Num(number) => f.write_str(&java_double(*number)),
            Self::Text(text) => f.write_str(text),
            Self::Whole => f.write_str("..."),
        }
    }
}

impl Val {
    /// A param of the request.
    pub(super) fn read(node: &Node) -> Option<Self> {
        Some(match &node.kind {
            Kind::Null => Self::Null,
            Kind::Bool(value) => Self::Bool(*value),
            Kind::Number(number) => match number.as_i64() {
                Some(whole) => Self::Int(whole),
                None => Self::Num(number.as_f64()?),
            },
            _ => return None,
        })
    }

    /// The value as a number.
    ///
    /// # Errors
    ///
    /// [`Failure`] for a `null` or a boolean.
    pub fn number(self) -> Result<f64, Failure> {
        match self {
            Self::Null => Err(Failure::Null),
            Self::Bool(_) | Self::Text(_) | Self::Whole => Err(Failure::Type),
            Self::Int(n) => Ok(to_f64(n)),
            Self::Num(x) => Ok(x),
        }
    }
}

/// What a script sees.
pub(super) struct Scope<'a> {
    pub params: &'a HashMap<String, Val>,
    pub values: &'a [f64],
    pub lang: Lang,
    pub ctx: &'a serde_json::Value,
    /// Where the loops around it are.
    pub entry: Option<&'a Entry<'a>>,
    pub budget: &'a Budget,
}

impl Scope<'_> {
    pub fn eval(&self, expr: &Expr) -> Result<Val, Failure> {
        Ok(match expr {
            Expr::Literal(value) => value.clone(),
            Expr::Ctx(steps) => path::read(self, steps)?,
            Expr::Param(name) => match self.params.get(name).cloned().unwrap_or(Val::Null) {
                Val::Int(n) if self.lang == Lang::Expression => Val::Num(to_f64(n)),
                Val::Null if self.lang == Lang::Expression => Val::Num(0.0),
                value => value,
            },
            Expr::Values => return Err(Failure::Type),
            Expr::Not(inner) => self.flag(!self.decides(inner)?),
            Expr::Neg(inner) => match self.eval(inner)? {
                Val::Int(n) => Val::Int(n.wrapping_neg()),
                value => Val::Num(-value.number()?),
            },
            Expr::Binary(Op::And, left, right) => {
                self.flag(self.decides(left)? && self.decides(right)?)
            }
            Expr::Binary(Op::Or, left, right) => {
                self.flag(self.decides(left)? || self.decides(right)?)
            }
            Expr::Binary(op, left, right) => {
                let (left, right) = (self.eval(left)?, self.eval(right)?);
                self.binary(*op, left, right)?
            }
            Expr::Choice(condition, then, otherwise) => {
                let chosen = if self.decides(condition)? {
                    then
                } else {
                    otherwise
                };
                self.eval(chosen)?
            }
            Expr::Each(each) => self.first(each)?,
            Expr::Math(name, args) => {
                let args = args
                    .iter()
                    .map(|arg| self.eval(arg))
                    .collect::<Result<Vec<_>, _>>()?;
                math(name, &args)?
            }
            Expr::Moving(name, args) => {
                let arg = match args.first() {
                    Some(arg) => self.eval(arg)?.number()?,
                    None => f64::NAN,
                };
                Val::Num(moving::call(name, self.values, arg))
            }
        })
    }

    /// A boolean, which an `expression` counts as 1 or 0.
    fn flag(&self, value: bool) -> Val {
        match self.lang {
            Lang::Painless => Val::Bool(value),
            Lang::Expression => Val::Num(f64::from(u8::from(value))),
        }
    }

    fn decides(&self, expr: &Expr) -> Result<bool, Failure> {
        match (self.eval(expr)?, self.lang) {
            (Val::Bool(value), _) => Ok(value),
            (value, Lang::Expression) => Ok(value.number()? != 0.0),
            (Val::Null, _) => Err(Failure::Null),
            _ => Err(Failure::Type),
        }
    }

    fn binary(&self, op: Op, left: Val, right: Val) -> Result<Val, Failure> {
        if matches!(op, Op::Eq | Op::Ne) {
            let same = match (&left, &right) {
                (Val::Null, Val::Null) => true,
                (Val::Bool(a), Val::Bool(b)) => a == b,
                (Val::Text(a), Val::Text(b)) => a == b,
                (Val::Int(_) | Val::Num(_), Val::Int(_) | Val::Num(_)) => {
                    left.number()?.partial_cmp(&right.number()?) == Some(Ordering::Equal)
                }
                _ => false,
            };
            return Ok(self.flag(same == (op == Op::Eq)));
        }
        if let (&Val::Int(a), &Val::Int(b)) = (&left, &right) {
            let whole = match op {
                Op::Add => Some(a.wrapping_add(b)),
                Op::Sub => Some(a.wrapping_sub(b)),
                Op::Mul => Some(a.wrapping_mul(b)),
                Op::Div | Op::Rem if b == 0 => return Err(Failure::Zero),
                Op::Div => Some(a.wrapping_div(b)),
                Op::Rem => Some(a.wrapping_rem(b)),
                _ => None,
            };
            if let Some(whole) = whole {
                return Ok(Val::Int(whole));
            }
        }
        let (a, b) = (left.number()?, right.number()?);
        Ok(match op {
            Op::Add => Val::Num(a + b),
            Op::Sub => Val::Num(a - b),
            Op::Mul => Val::Num(a * b),
            Op::Div => Val::Num(a / b),
            Op::Rem => Val::Num(a % b),
            Op::Lt => self.flag(a < b),
            Op::Le => self.flag(a <= b),
            Op::Gt => self.flag(a > b),
            _ => self.flag(a >= b),
        })
    }
}

/// `Math.name(args)`, or `Double.isNaN(args)`.
fn math(name: &str, args: &[Val]) -> Result<Val, Failure> {
    if let (&[Val::Int(a), Val::Int(b)], "max" | "min") = (args, name) {
        return Ok(Val::Int(if name == "max" { a.max(b) } else { a.min(b) }));
    }
    if let (&[Val::Int(a)], "abs") = (args, name) {
        return Ok(Val::Int(a.wrapping_abs()));
    }
    let x = args
        .first()
        .map_or(Ok(f64::NAN), |arg| arg.clone().number())?;
    let y = args
        .get(1)
        .map_or(Ok(f64::NAN), |arg| arg.clone().number())?;
    let either_nan = x.is_nan() || y.is_nan();
    Ok(Val::Num(match name {
        "abs" => x.abs(),
        "ceil" => x.ceil(),
        "floor" => x.floor(),
        "round" if x.is_nan() => return Ok(Val::Int(0)),
        "round" => return Ok(Val::Int(to_i64(x + 0.5))),
        "isNaN" => return Ok(Val::Bool(x.is_nan())),
        "sqrt" => x.sqrt(),
        "cbrt" => x.cbrt(),
        "exp" => x.exp(),
        "log" | "ln" => x.ln(),
        "log10" => x.log10(),
        "signum" if x == 0.0 => x,
        "signum" => x.signum(),
        "max" | "min" if either_nan => f64::NAN,
        "max" => x.max(y),
        "min" => x.min(y),
        _ => x.powf(y),
    }))
}
