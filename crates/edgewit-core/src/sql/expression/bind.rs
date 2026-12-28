//! An expression typed on the fields of an index: which signature each function meets, what its arguments are turned
//! into, and the errors of one given arguments it does not take.

use std::{collections::HashSet, sync::Arc};

use serde_json::Value;

use super::{
    Arith, Case, Dialect, Expr, Join, Key, Step, Unit,
    conditions::Pattern,
    convert,
    eval::{Bad, Context},
    lambda::{Each, Reduce},
    signature::{COMPARED, Function, NUMBER, NUMBERS, resolve},
    value::Val,
};
use crate::{
    mapping::FieldType,
    sql::{SqlError, kind::Kind, parser::Op},
};

mod choice;
mod lists;

/// An expression ready to run, and the type of its values.
#[derive(Debug, Clone)]
pub struct Bound {
    pub(super) node: Node,
    pub kind: Kind,
}

#[derive(Debug, Clone)]
pub(super) enum Node {
    Field(String),
    Constant(Val),
    Negate(Box<Bound>),
    Arith(Arith, Box<Bound>, Box<Bound>),
    Compare(Op, Box<Bound>, Box<Bound>),
    Join(Join, Box<Bound>, Box<Bound>),
    Not(Box<Bound>),
    IsNull(Box<Bound>),
    /// Whether any of them holds, as an `IN` asks.
    Any(Vec<Bound>),
    /// Whether the value is one of many constants, and whether `NULL` is one of them.
    Among(Box<Bound>, Arc<HashSet<Key>>, bool),
    Like(Box<Bound>, Box<Bound>),
    Regexp(Box<Bound>, Pattern),
    Case(Vec<(Bound, Bound)>, Box<Bound>),
    /// The first that is not `NULL`.
    First(Vec<Bound>),
    /// The value as one of the type of the whole.
    Cast(Box<Bound>),
    Interval(Box<Bound>, Unit),
    Call(&'static Function, Vec<Bound>),
    /// The list of the values.
    List(Vec<Bound>),
    /// That, with those of a list one by one.
    Appended(Vec<Bound>),
    /// Every value of a field.
    Values(String),
    Each(Box<Each>),
    Reduce(Box<Reduce>),
    Span(Box<Bound>, Step),
    /// What a hit highlights of a field, or of those of a pattern.
    Highlight(String),
}

/// How many constants of an `IN` are compared one by one.
const FEW: usize = 16;

/// The type of a field, or the error of one there is not.
pub type Fields<'a> = &'a dyn Fn(&str) -> Result<Kind, SqlError>;

/// `expr` in `dialect` on an index whose fields have the types `field` gives.
///
/// # Errors
///
/// What `field` answers for a field, a function or operator given arguments it does not take, and an unknown
/// function.
pub fn bind(expr: &Expr, dialect: Dialect, field: Fields) -> Result<Bound, SqlError> {
    let binder = Binder {
        dialect,
        field,
        in_lambda: false,
    };
    binder.bind(expr)
}

/// `expr` of PPL as one for the values of a list: its sums keep the type of their numbers.
///
/// # Errors
///
/// Those of [`bind`].
pub fn bind_each(expr: &Expr, field: Fields) -> Result<Bound, SqlError> {
    let binder = Binder {
        dialect: Dialect::Ppl,
        field,
        in_lambda: true,
    };
    binder.bind(expr)
}

struct Binder<'a> {
    dialect: Dialect,
    field: Fields<'a>,
    /// Whether the expression is one for the values of a list, whose sums keep their type.
    in_lambda: bool,
}

impl Bound {
    pub(super) fn new(kind: impl Into<Kind>, node: Node) -> Self {
        Self {
            node,
            kind: kind.into(),
        }
    }

    fn null() -> Self {
        Self::new(Kind::Undefined, Node::Constant(Val::Null))
    }

    /// The expression with its values as ones of the type that `core` names. Numbers of any type compute together,
    /// and stay what they are.
    fn into_core(self, core: &str) -> Self {
        let own = self.kind.core();
        let Some(kind) = Kind::of_core(core).filter(|_| own != core) else {
            return self;
        };
        if self.kind.rank().is_some() || own == "UNDEFINED" {
            return Self { kind, ..self };
        }
        Self::new(kind, Node::Cast(Box::new(self)))
    }
}

impl Binder<'_> {
    fn bind(&self, expr: &Expr) -> Result<Bound, SqlError> {
        let boxed = |expr: &Expr| self.bind(expr).map(Box::new);
        Ok(match expr {
            Expr::Field(name) => Bound::new((self.field)(name)?, Node::Field(name.clone())),
            Expr::Literal(value) => literal(value),
            Expr::Negate(inner) => {
                let inner = self.bind(inner)?;
                if inner.kind.rank().is_none() && inner.kind != Kind::Undefined {
                    return Err(self.mismatch("-", NUMBER, &[inner]));
                }
                Bound::new(inner.kind.clone(), Node::Negate(Box::new(inner)))
            }
            Expr::Arith(op, left, right) => {
                let [left, right] = self.pair(op.symbol(), NUMBERS, left, right)?;
                let summed = matches!(op, Arith::Add | Arith::Sub | Arith::Mul);
                let is_widened = self.dialect == Dialect::Ppl && !self.in_lambda;
                let kind = if is_widened && summed && left.kind.is_whole() {
                    FieldType::Long.into()
                } else {
                    left.kind.clone()
                };
                Bound::new(kind, Node::Arith(*op, Box::new(left), Box::new(right)))
            }
            Expr::Compare(op, left, right) => {
                self.compare(*op, self.bind(left)?, self.bind(right)?)?
            }
            Expr::Join(join, left, right) => {
                let name = match join {
                    Join::And => "and",
                    Join::Or => "or",
                    Join::Xor => "xor",
                };
                let [left, right] = self.pair(name, "{[BOOLEAN,BOOLEAN]}", left, right)?;
                truth(Node::Join(*join, Box::new(left), Box::new(right)))
            }
            Expr::Not(inner) => {
                let inner = self.takes("not", "{[BOOLEAN]}", vec![self.bind(inner)?])?;
                self::not(inner)
            }
            Expr::IsNull(inner) => truth(Node::IsNull(boxed(inner)?)),
            Expr::In(value, list) => {
                let value = self.bind(value)?;
                let each = |item: &Expr| self.compare(Op::Eq, value.clone(), self.bind(item)?);
                let any = list.iter().map(each).collect::<Result<Vec<_>, _>>()?;
                truth(self.among(&any)?.unwrap_or(Node::Any(any)))
            }
            Expr::Between(value, low, high) => {
                let value = self.bind(value)?;
                let from = self.compare(Op::Ge, value.clone(), self.bind(low)?)?;
                let to = self.compare(Op::Le, value, self.bind(high)?)?;
                truth(Node::Join(Join::And, Box::new(from), Box::new(to)))
            }
            Expr::Like(value, pattern) => {
                let [value, pattern] = self.pair("like", "{[STRING,STRING]}", value, pattern)?;
                truth(Node::Like(Box::new(value), Box::new(pattern)))
            }
            Expr::Regexp(value, pattern) => self.regexp(value, pattern)?,
            Expr::Case(case) => self.case(case)?,
            Expr::Cast(inner, name) => self.cast(self.bind(inner)?, name)?,
            Expr::Interval(inner, unit) => {
                let inner = self.bind(inner)?;
                if !inner.kind.is_whole() {
                    let details = format!(
                        "interval function expected {{[INTEGER,STRING],[LONG,STRING]}}, but got [{},STRING]",
                        inner.kind.core()
                    );
                    return Err(self.wrong(details));
                }
                Bound::new(Kind::Interval, Node::Interval(Box::new(inner), *unit))
            }
            Expr::Call(name, args) if self.is_of_lists(name) => self.list_call(name, args)?,
            Expr::Lambda(..) => return Err(self.wrong("Cannot create lambda function".to_owned())),
            Expr::Call(name, args) => {
                let args = args
                    .iter()
                    .map(|arg| self.bind(arg))
                    .collect::<Result<_, _>>()?;
                self.call(name, args)?
            }
            Expr::Span(inner, step) => self.span(self.bind(inner)?, step)?,
            // Answered before the statement that it stands in is bound.
            Expr::Select(_) | Expr::InSelect(..) | Expr::Exists(_) => {
                return Err(SqlError::semantic("A subquery cannot stand here"));
            }
            Expr::Search(_) => {
                return Err(self.wrong("A search in brackets cannot stand here".to_owned()));
            }
            // Read as a field by the statement that has its values.
            Expr::Window(_) => {
                return Err(SqlError::semantic("A window function cannot stand here"));
            }
            Expr::Highlight(call) => call.bound(self.field)?,
            Expr::FullText(call) => return Err(call.misplaced(self.dialect)),
            Expr::Aggregate(aggregate) => {
                let name = aggregate.function.name();
                return Err(self.wrong(format!("can't evaluate on aggregator: {name}")));
            }
        })
    }

    fn compare(&self, op: Op, left: Bound, right: Bound) -> Result<Bound, SqlError> {
        let mut pair = self
            .takes(op.symbol(), COMPARED, vec![left, right])?
            .into_iter();
        Ok(match (pair.next(), pair.next()) {
            (Some(left), Some(right)) => truth(Node::Compare(op, Box::new(left), Box::new(right))),
            _ => Bound::null(),
        })
    }

    /// The comparisons `any` of one value with more than [`FEW`] constants as one look among them; `None` where they are
    /// fewer, or not of one type.
    fn among(&self, any: &[Bound]) -> Result<Option<Node>, SqlError> {
        if any.len() <= FEW {
            return Ok(None);
        }
        let context = Context::new(self.dialect);
        let (mut keys, mut has_null) = (HashSet::new(), false);
        let mut value: Option<&Bound> = None;
        for one in any {
            let Node::Compare(Op::Eq, left, right) = &one.node else {
                return Ok(None);
            };
            let is_constant = match &right.node {
                Node::Constant(_) => true,
                Node::Cast(inner) => matches!(inner.node, Node::Constant(_)),
                _ => false,
            };
            if !is_constant || value.is_some_and(|value| value.kind != left.kind) {
                return Ok(None);
            }
            value = Some(left);
            match right.key(&context, &|_| Value::Null)? {
                Some(key) => {
                    keys.insert(key);
                }
                None => has_null = true,
            }
        }
        Ok(value.map(|value| Node::Among(Box::new(value.clone()), Arc::new(keys), has_null)))
    }

    fn regexp(&self, value: &Expr, pattern: &Expr) -> Result<Bound, SqlError> {
        let [value, bound] = self.pair("regexp", "{[STRING,STRING]}", value, pattern)?;
        let Node::Constant(Val::Text(text)) = &bound.node else {
            return Err(SqlError::unsupported("A REGEXP pattern that is no string"));
        };
        let pattern = Pattern::new(text, self.dialect).map_err(|bad| bad.error(self.dialect))?;
        let kind = match self.dialect {
            Dialect::Sql => FieldType::Integer,
            Dialect::Ppl => FieldType::Boolean,
        };
        Ok(Bound::new(kind, Node::Regexp(Box::new(value), pattern)))
    }

    fn case(&self, case: &Case) -> Result<Bound, SqlError> {
        let mut whens = Vec::new();
        for (when, then) in &case.whens {
            let when = match &case.operand {
                Some(operand) => self.compare(Op::Eq, self.bind(operand)?, self.bind(when)?)?,
                None => self.bind(when)?,
            };
            if !matches!(when.kind.core(), "BOOLEAN" | "UNDEFINED") {
                let kind = when.kind.core();
                return Err(self.wrong(format!(
                    "invalid to get booleanValue from value of type {kind}"
                )));
            }
            whens.push((when, self.bind(then)?));
        }
        let otherwise = case
            .otherwise
            .as_ref()
            .map_or_else(|| Ok(Bound::null()), |expr| self.bind(expr))?;
        Self::cases(whens, otherwise)
    }

    fn span(&self, inner: Bound, step: &Step) -> Result<Bound, SqlError> {
        if step.is_empty() {
            return Err(Bad::of("ArithmeticException", "/ by zero").error(self.dialect));
        }
        let is_number = inner.kind.rank().is_some();
        if !is_number && !inner.kind.is_temporal() || is_number && step.unit.is_some() {
            let kind = inner.kind.core();
            return Err(self.wrong(format!("A span is of numbers or times, but got [{kind}]")));
        }
        let is_fraction = is_number && !step.size.is_i64();
        let kind = if is_fraction && inner.kind.is_whole() {
            FieldType::Double.into()
        } else {
            inner.kind.clone()
        };
        Ok(Bound::new(kind, Node::Span(Box::new(inner), step.clone())))
    }

    fn cast(&self, inner: Bound, name: &str) -> Result<Bound, SqlError> {
        let Some(kind) = convert::target(name) else {
            let why = format!("Unsupported cast type {name}");
            return Err(Bad::of("SqlParseException", why).error(self.dialect));
        };
        if self.dialect == Dialect::Ppl && inner.kind.core() == "ARRAY" {
            let why = format!("Cannot cast an array to {}", kind.core());
            return Err(Bad::illegal(why).error(self.dialect));
        }
        if let Some(sources) = convert::sources(&kind)
            && resolve(sources, std::slice::from_ref(&inner.kind)).is_none()
        {
            return Err(self.mismatch(&format!("cast_to_{name}"), sources, &[inner]));
        }
        Ok(Bound::new(kind, Node::Cast(Box::new(inner))))
    }

    fn call(&self, name: &str, args: Vec<Bound>) -> Result<Bound, SqlError> {
        // `like` of three arguments is a function, of two an operator.
        let function = Function::named(name, self.dialect);
        if let Some(function) = function.filter(|_| name != "like" || args.len() == 3) {
            if name == "concat"
                && self.dialect == Dialect::Sql
                && let Some(other) = args
                    .iter()
                    .find(|arg| !matches!(arg.kind.core(), "STRING" | "UNDEFINED"))
            {
                let kind = other.kind.core();
                return Err(self.wrong(format!(
                    "invalid to get stringValue from value of type {kind}"
                )));
            }
            // A text is no time here, and none is read from it.
            if name == "strftime"
                && args.len() == 2
                && args[0].kind.is_string()
                && args[1].kind.is_string()
            {
                return Ok(Bound {
                    kind: FieldType::Keyword.into(),
                    ..Bound::null()
                });
            }
            let args = self.takes(shown_name(name), function.takes, args)?;
            let kinds: Vec<Kind> = args.iter().map(|arg| arg.kind.clone()).collect();
            return Ok(Bound::new(
                function.kind(self.dialect, &kinds),
                Node::Call(function, args),
            ));
        }
        self.choose(name, args)
    }

    /// Two operands, each as the function or operator `name` takes them.
    fn pair(
        &self,
        name: &str,
        takes: &'static str,
        left: &Expr,
        right: &Expr,
    ) -> Result<[Bound; 2], SqlError> {
        let args = self.takes(name, takes, vec![self.bind(left)?, self.bind(right)?])?;
        Ok(args
            .try_into()
            .unwrap_or_else(|_| [Bound::null(), Bound::null()]))
    }

    /// `args` as the signature of `takes` they meet has them. In PPL a string that is compared or computed with stands
    /// for a number too, `NULL` where it reads as none.
    fn takes(
        &self,
        name: &str,
        takes: &'static str,
        args: Vec<Bound>,
    ) -> Result<Vec<Bound>, SqlError> {
        let mut kinds: Vec<Kind> = args.iter().map(|arg| arg.kind.clone()).collect();
        let mut wanted = resolve(takes, &kinds);
        let chosen = matches!(name, "if" | "ifnull" | "nullif");
        if wanted.is_none() && self.dialect == Dialect::Ppl && !chosen {
            for kind in kinds.iter_mut().filter(|kind| kind.is_string()) {
                *kind = FieldType::Double.into();
            }
            wanted = resolve(takes, &kinds);
        }
        let Some(wanted) = wanted else {
            return Err(self.mismatch(name, takes, &args));
        };
        Ok(args
            .into_iter()
            .zip(wanted)
            .map(|(arg, core)| arg.into_core(core))
            .collect())
    }

    /// The error of `name` given `args` where it takes `expected`.
    fn mismatch(&self, name: &str, expected: &str, args: &[Bound]) -> SqlError {
        let got = args
            .iter()
            .map(|arg| arg.kind.core())
            .collect::<Vec<_>>()
            .join(",");
        let expected = expected.replace("WHOLE", "INTEGER");
        self.wrong(match self.dialect {
            Dialect::Sql => format!("{name} function expected {expected}, but got [{got}]"),
            Dialect::Ppl => {
                let name = name.to_ascii_uppercase();
                format!("{name} function expects {expected}, but got [{got}]")
            }
        })
    }

    fn wrong(&self, message: String) -> SqlError {
        Bad::evaluation(message).error(self.dialect)
    }
}

/// The name of the function `name` in the errors.
fn shown_name(name: &str) -> &str {
    match name {
        "isempty" => "is_empty",
        "isblank" => "is_blank",
        "ispresent" => "is_present",
        "regexp_replace" => "replace",
        "regex_match" => "regexp_match",
        name => name,
    }
}

fn truth(node: Node) -> Bound {
    Bound::new(FieldType::Boolean, node)
}

fn not(mut inner: Vec<Bound>) -> Bound {
    inner
        .pop()
        .map_or_else(Bound::null, |inner| truth(Node::Not(Box::new(inner))))
}

/// A literal: a whole number an `integer` where one holds it.
fn literal(value: &Value) -> Bound {
    let kind = match value {
        Value::Null => Kind::Undefined,
        Value::Number(number) => match number.as_i64() {
            Some(whole) if i32::try_from(whole).is_ok() => FieldType::Integer.into(),
            Some(_) => FieldType::Long.into(),
            None => FieldType::Double.into(),
        },
        Value::Bool(_) => FieldType::Boolean.into(),
        _ => FieldType::Keyword.into(),
    };
    let value = Val::read(&kind, value.clone());
    Bound::new(kind, Node::Constant(value))
}

#[cfg(test)]
mod tests;
