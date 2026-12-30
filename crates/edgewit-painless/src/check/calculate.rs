//! Calculations, comparisons and assignments: the type that each is done in.

use super::{
    Checker, Want, cannot_cast, converted,
    expression::{decimal, named, number},
};
use crate::{
    ast::{Expr, Kind, Op},
    code::{Change, Code, Constant, Does},
    fault::{Fault, compile},
    types::{Cast, Num, Type, added, cast, compared, promoted, promoted_both, xored},
    value::Value,
};

impl Checker<'_> {
    pub(super) fn unary(
        &mut self,
        op: Op,
        of: &Expr,
        at: usize,
        want: &Want,
    ) -> Result<(Does, Type), Fault> {
        let negative = match &of.kind {
            Kind::Number { text, radix } if op == Op::Sub => {
                Some(number(&format!("-{text}"), *radix, want, of.at)?)
            }
            Kind::Decimal(text) if op == Op::Sub => Some(decimal(&format!("-{text}"), of.at)?),
            _ => None,
        };
        if let Some(negative) = negative {
            let kind = match negative {
                Constant::Byte(_) => Num::Byte,
                Constant::Short(_) => Num::Short,
                Constant::Long(_) => Num::Long,
                Constant::Float(_) => Num::Float,
                Constant::Double(_) => Num::Double,
                _ => Num::Int,
            };
            return Ok((
                Does::Placed(Box::new(Code {
                    at: of.at,
                    does: Does::Constant(negative),
                })),
                Type::Num(kind),
            ));
        }
        if op == Op::Not {
            let code = self.typed(of, &Type::Bool, false)?;
            return Ok((Does::Not(Box::new(code)), Type::Bool));
        }
        let (code, from) = self.value(of, Want::read())?;
        let to = promoted(&from, op != Op::BitNot).ok_or_else(|| {
            let ((sign, name), from) = (op.names(), from.name());
            let why = format!("cannot apply the {name} operator [{sign}] to the type [{from}]");
            cannot_cast(at, why)
        })?;
        let code = converted(code, &from, &to, false, false)?;
        let does = Does::Unary(op, to.clone(), Box::new(code));
        Ok(adapted(at, does, to, want))
    }

    pub(super) fn binary(
        &mut self,
        op: Op,
        left: &Expr,
        right: &Expr,
        at: usize,
        want: &Want,
    ) -> Result<(Does, Type), Fault> {
        match op {
            Op::And | Op::Or => {
                let left = Box::new(self.typed(left, &Type::Bool, false)?);
                let right = Box::new(self.typed(right, &Type::Bool, false)?);
                let does = if op == Op::And {
                    Does::And(left, right)
                } else {
                    Does::Or(left, right)
                };
                return Ok((does, Type::Bool));
            }
            Op::Find | Op::Match => return self.matched(op, left, right),
            _ => {}
        }
        let (one, from) = self.value(left, Want::read())?;
        let (two, other) = self.value(right, Want::read())?;
        let shifts = matches!(op, Op::Left | Op::Right | Op::Unsigned);
        let is_compared = is_comparison(op);
        let is_same = matches!(op, Op::Equal | Op::Same | Op::NotEqual | Op::NotSame);
        let to = match op {
            Op::Add => added(&from, &other),
            Op::Xor => xored(&from, &other),
            Op::BitAnd | Op::BitOr => promoted_both(&from, &other, false),
            _ if is_same => compared(&from, &other),
            _ if shifts => promoted(&other, false).and_then(|_| promoted(&from, false)),
            _ => promoted_both(&from, &other, true),
        };
        let to = to.ok_or_else(|| cannot_apply(op, &from, &other, at))?;
        if is_same && left.kind == Kind::Null && right.kind == Kind::Null {
            return Err(compile(at, "extraneous comparison of [null] constants"));
        }
        if op == Op::Add && to.is_class("java.lang.String") {
            let mut parts = parts(one);
            parts.extend(self::parts(two));
            let joined = Does::Join(parts);
            return Ok((joined, to));
        }
        let (one, two) = if to == Type::Def {
            (one, two)
        } else if shifts {
            shifted((one, &from), (two, &other), &to)?
        } else {
            (
                converted(one, &from, &to, false, false)?,
                converted(two, &other, &to, false, false)?,
            )
        };
        let (one, two) = (Box::new(one), Box::new(two));
        if is_compared {
            return Ok((Does::Compare(op, to, one, two), Type::Bool));
        }
        if let (Some(one), Some(two)) = (constant(&one), constant(&two)) {
            let folded = crate::run::known(op, &one, &two).map_err(|fault| fault.or_at(at))?;
            if let Some(folded) = folded.constant() {
                return Ok((Does::Constant(folded), to));
            }
        }
        let does = Does::Calculate(op, to.clone(), one, two);
        // A shift by a value of any type gives one of any type.
        let is_open = to == Type::Def || (shifts && other == Type::Def);
        let to = if is_open { Type::Def } else { to };
        Ok(adapted(at, does, to, want))
    }

    fn matched(&mut self, op: Op, left: &Expr, right: &Expr) -> Result<(Does, Type), Fault> {
        let text = Type::class("String");
        let pattern = Type::class("Pattern");
        let (one, from) = self.value(left, Want::read())?;
        let (two, other) = self.value(right, Want::read())?;
        let one = converted(one, &from, &text, false, false)?;
        let two = converted(two, &other, &pattern, false, false)?;
        let does = Does::Matches(Box::new(one), Box::new(two), op == Op::Match);
        Ok((does, Type::Bool))
    }

    pub(super) fn assign(&mut self, of: &Expr, want: &Want) -> Result<(Does, Type), Fault> {
        let Kind::Assign {
            to,
            op,
            value,
            is_before,
        } = &of.kind
        else {
            return Err(compile(of.at, "illegal tree structure"));
        };
        let (target, holds, is_open) = self.target(to)?;
        let gives = |holds: Type| if want.is_read { holds } else { Type::Void };
        let Some(op) = op else {
            if is_open {
                let (code, from) = self.value(value, Want::read())?;
                if from == Type::Void {
                    let why = "invalid assignment: cannot assign type [void]";
                    return Err(compile(of.at, why));
                }
                return Ok((Does::Assign(Box::new(target), Box::new(code)), gives(from)));
            }
            let code = self.typed(value, &holds, false)?;
            let does = Does::Assign(Box::new(target), Box::new(code));
            return Ok((does, gives(holds)));
        };
        let (code, from) = self.value(value, Want::read())?;
        let shifts = matches!(op, Op::Left | Op::Right | Op::Unsigned);
        let done = match op {
            Op::Add => added(&holds, &from),
            Op::BitAnd | Op::Xor | Op::BitOr => xored(&holds, &from),
            _ if shifts => promoted(&from, false).and_then(|_| promoted(&holds, false)),
            _ => promoted_both(&holds, &from, true),
        };
        let done = done.ok_or_else(|| {
            let ((sign, _), one, two) = (op.names(), holds.name(), from.name());
            let why = format!(
                "invalid compound assignment: cannot apply [{sign}=] to types [{one}] and [{two}]"
            );
            cannot_cast(of.at, why)
        })?;
        let code = if done.is_class("java.lang.String") {
            code
        } else if shifts {
            let nothing = Code {
                at: code.at,
                does: Does::Constant(Constant::Null),
            };
            shifted((nothing, &done), (code, &from), &done)?.1
        } else {
            converted(code, &from, &done, false, false)?
        };
        let refuse = |why| cannot_cast(of.at, why);
        let change = Change {
            to: target,
            op: *op,
            value: code,
            up: cast(&holds, &done, false, false).map_err(refuse)?,
            down: cast(&done, &holds, true, false).map_err(refuse)?,
            of: done,
            is_before: *is_before,
        };
        Ok((Does::Change(Box::new(change)), gives(holds)))
    }
}

fn is_comparison(op: Op) -> bool {
    let compares = [
        Op::Less,
        Op::AtMost,
        Op::Greater,
        Op::AtLeast,
        Op::Equal,
        Op::Same,
        Op::NotEqual,
        Op::NotSame,
    ];
    compares.contains(&op)
}

/// The two sides of a shift, whose right one is cut to an `int`.
fn shifted(
    (left, from): (Code, &Type),
    (right, by): (Code, &Type),
    to: &Type,
) -> Result<(Code, Code), Fault> {
    let left = converted(left, from, to, false, false)?;
    let is_long = *by == Type::Num(Num::Long);
    let by_type = promoted(by, false).unwrap_or(Type::Def);
    let right = if *to == Type::Def || by_type == Type::Def {
        right
    } else if is_long {
        converted(right, by, &Type::INT, true, false)?
    } else {
        converted(right, by, &by_type, false, false)?
    };
    Ok((left, right))
}

fn cannot_apply(op: Op, left: &Type, right: &Type, at: usize) -> Fault {
    let ((sign, name), one, two) = (op.names(), left.name(), right.name());
    let why = format!("cannot apply the {name} operator [{sign}] to the types [{one}] and [{two}]");
    cannot_cast(at, why)
}

/// The number that `of` always is.
pub(super) fn constant(of: &Code) -> Option<Value> {
    match &of.does {
        Does::Constant(of) => Some(of.value()).filter(|of| of.num().is_some()),
        Does::Cast(Cast::Number(num), of) => Some(constant(of)?.number_as(*num)),
        Does::Placed(of) => constant(of),
        _ => None,
    }
}

/// What came of a value of any type, as one of the type that its place asks for.
pub(super) fn adapted(at: usize, does: Does, from: Type, want: &Want) -> (Does, Type) {
    let Some(to) = want.to.clone().filter(|_| from == Type::Def) else {
        return (does, from);
    };
    if to == Type::Def || to == Type::Void {
        return (does, from);
    }
    if want.is_explicit {
        return (does, from);
    }
    let code = Box::new(Code { at, does });
    (Does::Adapted(to.clone(), code), to)
}

/// The refusal of an assignment to something that cannot be written to.
pub(super) fn cannot_assign(to: &Expr) -> Fault {
    let what = match &to.kind {
        Kind::Unary(op, _) | Kind::Binary(op, ..) => named(*op),
        Kind::Number { text, .. } => format!("numeric constant [{text}]"),
        Kind::Decimal(text) => format!("decimal constant [{text}]"),
        Kind::Text(text) => format!("string constant [{text}]"),
        Kind::Bool(truth) => format!("boolean constant [{truth}]"),
        Kind::Null => "null constant".to_owned(),
        Kind::Regex { pattern, flags } => {
            format!("regex constant [{pattern}] with flags [{flags}]")
        }
        Kind::Cast(class, _) => format!("an explicit cast with target type [{class}]"),
        Kind::InstanceOf(_, class) => format!("instanceof with target type [{class}]"),
        Kind::Choice(..) => "conditional operation [?:]".to_owned(),
        Kind::Elvis(..) => "elvis operation [?:]".to_owned(),
        Kind::List(_) => "list initializer".to_owned(),
        Kind::Map(_) => "map initializer".to_owned(),
        Kind::Array { .. } => "new array".to_owned(),
        Kind::New { class, given } => {
            let count = given.len();
            let why = format!(
                "invalid assignment cannot assign a value to new object with constructor [{class}/{count}]"
            );
            return compile(to.at, why);
        }
        Kind::Call { name, given, .. } => format!("method call [{name}/{}]", given.len()),
        Kind::Own { name, given } => format!("function call [{name}/{}]", given.len()),
        _ => "it".to_owned(),
    };
    compile(
        to.at,
        format!("invalid assignment: cannot assign a value to {what}"),
    )
}

/// What a text is joined of, if it is; else `of` itself.
fn parts(of: Code) -> Vec<Code> {
    match of.does {
        Does::Join(parts) => parts,
        _ => vec![of],
    }
}
