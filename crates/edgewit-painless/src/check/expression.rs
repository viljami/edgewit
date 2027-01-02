//! Expressions: what stands in the script, and what it makes.

use std::sync::Arc;

use super::{Checker, Want, calculate, converted};
use crate::{
    ast::{Expr, Kind, Op},
    code::{Code, Constant, Does},
    fault::{Fault, compile},
    pattern::Pattern,
    types::{Num, Type, chosen},
};

/// What an expression turned out to be.
pub(super) enum Found {
    Value(Code, Type),
    /// The name of a type.
    Static(Type),
    /// The start of a longer name, such as `java.util`.
    Partial(String),
}

impl Checker<'_> {
    /// `of` as a value.
    pub(super) fn value(&mut self, of: &Expr, want: Want) -> Result<(Code, Type), Fault> {
        match self.visit(of, want)? {
            Found::Value(code, from) => Ok((code, from)),
            Found::Static(class) => {
                let class = class.name();
                let why = format!("value required: instead found unexpected type [{class}]");
                Err(compile(of.at, why))
            }
            Found::Partial(name) => Err(compile(of.at, format!("cannot resolve symbol [{name}]"))),
        }
    }

    pub(super) fn visit(&mut self, of: &Expr, want: Want) -> Result<Found, Fault> {
        let at = of.at;
        let (does, from) = match &of.kind {
            Kind::Symbol(name) => return self.symbol(name, at, &want),
            Kind::Field { .. } => return self.field(of, &want),
            Kind::Item { of: list, index } => {
                let (code, of) = self.item(list, index, at, &want)?;
                return Ok(Found::Value(code, of));
            }
            Kind::Call { .. } => self.call(of, &want)?,
            Kind::Own { name, given } => self.own_call(name, given, at)?,
            Kind::New { class, given } => self.made(class, given, at)?,
            Kind::Assign { .. } => self.assign(of, &want)?,
            _ => {
                if !want.is_read {
                    return Err(compile(at, unused(&of.kind)));
                }
                self.computed_only(of, want)?
            }
        };
        Ok(Found::Value(Code { at, does }, from))
    }

    /// Expressions that do nothing but give a value.
    fn computed_only(&mut self, of: &Expr, want: Want) -> Result<(Does, Type), Fault> {
        let at = of.at;
        Ok(match &of.kind {
            Kind::Number { text, radix } => constant(number(text, *radix, &want, at)?),
            Kind::Decimal(text) => constant(decimal(text, at)?),
            Kind::Text(text) => constant(Constant::Text(text.as_str().into())),
            Kind::Bool(truth) => constant(Constant::Bool(*truth)),
            Kind::Null => {
                let to = want.to.unwrap_or_else(|| Type::class("Object"));
                if to.is_primitive() {
                    let why = format!("Cannot cast null to a primitive type [{}].", to.name());
                    return Err(compile(at, why));
                }
                (Does::Constant(Constant::Null), to)
            }
            Kind::Regex { pattern, flags } => {
                // Java makes the pattern in a step of its own.
                self.starts.push(at);
                (regex(pattern, flags, at)?, Type::class("Pattern"))
            }
            Kind::Unary(op, of) => self.unary(*op, of, at, &want)?,
            Kind::Binary(op, left, right) => self.binary(*op, left, right, at, &want)?,
            Kind::InstanceOf(of, class) => {
                let is = self
                    .named(class)
                    .ok_or_else(|| compile(at, format!("Not a type [{class}].")))?;
                let (code, _) = self.value(of, Want::read())?;
                (Does::InstanceOf(Box::new(code), is), Type::Bool)
            }
            Kind::Choice(when, then, other) => self.choose(when, then, other, at, &want)?,
            Kind::Elvis(left, right) => self.elvis(left, right, at, &want)?,
            Kind::Cast(class, of) => {
                let to = self
                    .named(class)
                    .ok_or_else(|| compile(at, format!("cannot resolve type [{class}]")))?;
                let want = Want {
                    is_explicit: true,
                    ..Want::typed(&to)
                };
                let code = self.wanted(of, want, false)?;
                let inner = code.place();
                let folded = calculate::constant(&code).and_then(|value| value.constant());
                let does = match folded.map_or(code.does, Does::Constant) {
                    does @ Does::Cast(..) => does,
                    does => Does::Placed(Box::new(Code { at: inner, does })),
                };
                return Ok((does, to));
            }
            Kind::List(items) => {
                let items = self.all(items, &Type::Def)?;
                (Does::List(items), Type::class("ArrayList"))
            }
            Kind::Map(pairs) => {
                let mut codes = Vec::new();
                for (key, value) in pairs {
                    let key = self.typed(key, &Type::Def, true)?;
                    codes.push((key, self.typed(value, &Type::Def, true)?));
                }
                (Does::Map(codes), Type::class("HashMap"))
            }
            Kind::Array {
                class,
                given,
                is_filled,
            } => self.array(class, given, *is_filled, at)?,
            Kind::Lambda(lambda) => self.lambda(lambda, at, want.to.as_ref())?,
            Kind::Reference { of, name } => self.reference(of, name, at, want.to.as_ref())?,
            _ => return Err(compile(at, "illegal tree structure")),
        })
    }

    fn all(&mut self, items: &[Expr], to: &Type) -> Result<Vec<Code>, Fault> {
        let mut codes = Vec::new();
        for item in items {
            codes.push(self.typed(item, to, true)?);
        }
        Ok(codes)
    }

    /// The arguments of a call, each of the type that it takes.
    pub(super) fn arguments(&mut self, given: &[Expr], takes: &[Type]) -> Result<Vec<Code>, Fault> {
        let mut codes = Vec::new();
        for (value, to) in given.iter().zip(takes) {
            codes.push(self.typed(value, to, true)?);
        }
        Ok(codes)
    }

    fn array(
        &mut self,
        class: &str,
        given: &[Expr],
        is_filled: bool,
        at: usize,
    ) -> Result<(Does, Type), Fault> {
        let of = self.named(class);
        let of = of.ok_or_else(|| compile(at, format!("Not a type [{class}].")))?;
        let item = match &of {
            Type::Array(item) => (**item).clone(),
            _ => Type::Def,
        };
        let does = if is_filled {
            Does::Filled(item.clone(), self.all(given, &item)?)
        } else {
            Does::Array(of.clone(), self.all(given, &Type::INT)?)
        };
        Ok((does, of))
    }

    fn made(&mut self, class: &str, given: &[Expr], at: usize) -> Result<(Does, Type), Fault> {
        let of = self.named(class);
        let of = of.ok_or_else(|| compile(at, format!("Not a type [{class}].")))?;
        let count = given.len();
        let maker = match &of {
            Type::Class(class) => class.maker(count),
            _ => None,
        };
        let maker = maker.ok_or_else(|| {
            let name = of.name();
            compile(
                at,
                format!("constructor [{name}, <init>/{count}] not found"),
            )
        })?;
        let given = self.arguments(given, &maker.takes)?;
        Ok((Does::Call(maker, given), of))
    }

    /// Two values of which one is chosen, as values of one type.
    fn sides(
        &mut self,
        left: &Expr,
        right: &Expr,
        want: &Want,
    ) -> Result<[(Code, Type); 2], Fault> {
        let want = Want {
            is_read: true,
            ..want.clone()
        };
        let left = self.value(left, want.clone())?;
        Ok([left, self.value(right, want)?])
    }

    fn choose(
        &mut self,
        when: &Expr,
        then: &Expr,
        other: &Expr,
        at: usize,
        want: &Want,
    ) -> Result<(Does, Type), Fault> {
        let when = self.typed(when, &Type::Bool, false)?;
        let [(then, one), (other, two)] = self.sides(then, other, want)?;
        let to = want.to.clone().or_else(|| chosen(&one, &two));
        let to = to.ok_or_else(|| {
            let (one, two) = (one.name(), two.name());
            let why = format!(
                "cannot apply the conditional operator [?:] to the types [{one}] and [{two}]"
            );
            super::cannot_cast(at, why)
        })?;
        // A target that a call's argument has allows its casts; what stands alone does not.
        let is_internal = want.to.is_some();
        let then = converted(then, &one, &to, want.is_explicit, is_internal)?;
        let other = converted(other, &two, &to, want.is_explicit, is_internal)?;
        let does = Does::Choice(Box::new(when), Box::new(then), Box::new(other));
        Ok((does, to))
    }

    fn elvis(
        &mut self,
        left: &Expr,
        right: &Expr,
        at: usize,
        want: &Want,
    ) -> Result<(Does, Type), Fault> {
        if want.to.as_ref().is_some_and(Type::is_primitive) {
            return Err(compile(at, "Elvis operator cannot return primitives"));
        }
        let [(first, one), (other, two)] = self.sides(left, right, want)?;
        let useless = match &left.kind {
            Kind::Null => Some("LHS is null"),
            Kind::Bool(_) | Kind::Number { .. } | Kind::Decimal(_) | Kind::Text(_) => {
                Some("LHS is a constant")
            }
            _ if one.is_primitive() => Some("LHS is a primitive"),
            _ if right.kind == Kind::Null => Some("RHS is null"),
            _ => None,
        };
        if let Some(why) = useless {
            return Err(compile(at, format!("Extraneous elvis operator. {why}.")));
        }
        let to = want.to.clone().or_else(|| chosen(&one, &two));
        let to = to.unwrap_or(Type::Def);
        let is_internal = want.to.is_some();
        let first = converted(first, &one, &to, want.is_explicit, is_internal)?;
        let other = converted(other, &two, &to, want.is_explicit, is_internal)?;
        Ok((Does::Elvis(Box::new(first), Box::new(other)), to))
    }

    fn symbol(&mut self, name: &str, at: usize, want: &Want) -> Result<Found, Fault> {
        if let Some(class @ Type::Class(_)) = self.named(name) {
            if !want.is_read {
                let why = format!("not a statement: static type [{}] not used", class.name());
                return Err(compile(at, why));
            }
            return Ok(Found::Static(class));
        }
        if !self.is_defined(name) {
            return Ok(Found::Partial(name.to_owned()));
        }
        if !want.is_read {
            let why = format!("not a statement: variable [{name}] not used");
            return Err(compile(at, why));
        }
        let Some(variable) = self.variable(name) else {
            return Ok(Found::Partial(name.to_owned()));
        };
        let does = Does::Local(variable.slot);
        Ok(Found::Value(Code { at, does }, variable.of))
    }
}

/// A constant with its type.
fn constant(of: Constant) -> (Does, Type) {
    let class = match &of {
        Constant::Null => Type::class("Object"),
        Constant::Bool(_) => Type::Bool,
        Constant::Byte(_) => Type::Num(Num::Byte),
        Constant::Short(_) => Type::Num(Num::Short),
        Constant::Char(_) => Type::Num(Num::Char),
        Constant::Int(_) => Type::INT,
        Constant::Long(_) => Type::Num(Num::Long),
        Constant::Float(_) => Type::Num(Num::Float),
        Constant::Double(_) => Type::Num(Num::Double),
        Constant::Text(_) => Type::class("String"),
        Constant::Of(class, name) => class.constant(name).map_or(Type::Def, |(of, _)| of.clone()),
    };
    (Does::Constant(of), class)
}

/// A whole number, which may be read as the narrow type that its place asks for.
pub(super) fn number(text: &str, radix: u32, want: &Want, at: usize) -> Result<Constant, Fault> {
    let refuse = |name: &str| compile(at, format!("Invalid {name} constant [{text}]."));
    let cut = &text[..text.len().saturating_sub(1)];
    // In a number of base 16, `d` and `f` are digits.
    match text.chars().next_back() {
        Some('d' | 'D') if radix == 10 => {
            return cut
                .parse()
                .map(Constant::Double)
                .map_err(|_| refuse("double"));
        }
        Some('f' | 'F') if radix == 10 => {
            return cut
                .parse()
                .map(Constant::Float)
                .map_err(|_| refuse("float"));
        }
        Some('l' | 'L') => {
            let number = i64::from_str_radix(cut, radix);
            return number.map(Constant::Long).map_err(|_| refuse("long"));
        }
        _ => {}
    }
    let Ok(number) = i32::from_str_radix(text, radix) else {
        let mut refusal = refuse("int");
        if i64::from_str_radix(text, radix).is_ok() {
            refusal.why = Some(format!(
                "Invalid int constant [{text}]. If you want a long constant then change it to [{text}L]."
            ));
        }
        return Err(refusal);
    };
    let narrow = match want.to {
        Some(Type::Num(Num::Byte)) => i8::try_from(number).ok().map(Constant::Byte),
        Some(Type::Num(Num::Short)) => i16::try_from(number).ok().map(Constant::Short),
        Some(Type::Num(Num::Char)) => u16::try_from(number).ok().map(Constant::Char),
        _ => None,
    };
    Ok(narrow.unwrap_or(Constant::Int(number)))
}

pub(super) fn decimal(text: &str, at: usize) -> Result<Constant, Fault> {
    let refuse = |name: &str| compile(at, format!("Invalid {name} constant [{text}]."));
    if let Some(cut) = text.strip_suffix(['f', 'F']) {
        return cut
            .parse()
            .map(Constant::Float)
            .map_err(|_| refuse("float"));
    }
    let cut = text.strip_suffix(['d', 'D']).unwrap_or(text);
    cut.parse()
        .map(Constant::Double)
        .map_err(|_| refuse("double"))
}

fn regex(pattern: &str, flags: &str, at: usize) -> Result<Does, Fault> {
    if let Some(flag) = flags.chars().find(|flag| !"cilmsUux".contains(*flag)) {
        let why = format!("invalid regular expression: unknown flag [{flag}]");
        return Err(compile(at, why));
    }
    let read = Pattern::new(pattern, flags).map_err(|place| {
        let why = format!(
            "invalid regular expression: could not compile regex constant [{pattern}] with flags [{flags}]"
        );
        compile(at + 1 + place, why)
    })?;
    Ok(Does::Pattern(Arc::new(read)))
}

/// Why an expression cannot stand alone.
fn unused(kind: &Kind) -> String {
    let what = match kind {
        Kind::Number { text, .. } => format!("numeric constant [{text}] not used"),
        Kind::Decimal(text) => format!("decimal constant [{text}] not used"),
        Kind::Text(text) => format!("string constant [{text}] not used"),
        Kind::Bool(truth) => format!("boolean constant [{truth}] not used"),
        Kind::Null => "null constant not used".to_owned(),
        Kind::Regex { pattern, flags } => {
            format!("regex constant [{pattern}] with flags [{flags}] not used")
        }
        Kind::Unary(op, _) | Kind::Binary(op, ..) => format!("result not used from {}", named(*op)),
        Kind::InstanceOf(_, class) => {
            format!("result not used from instanceof with target type [{class}]")
        }
        Kind::Choice(..) => "result not used from conditional operation [?:]".to_owned(),
        Kind::Elvis(..) => "result not used from elvis operation [?:]".to_owned(),
        Kind::Cast(class, _) => {
            format!("result not used from explicit cast with target type [{class}]")
        }
        Kind::List(_) => "result not used from list initializer".to_owned(),
        Kind::Map(_) => "result not used from map initializer".to_owned(),
        Kind::Array { .. } => "result not used from new array".to_owned(),
        Kind::Lambda(_) => "lambda not used".to_owned(),
        Kind::Reference { of, name } => format!("function reference [{of}:{name}] not used"),
        _ => "result not used".to_owned(),
    };
    format!("not a statement: {what}")
}

/// `addition operation [+]`.
pub(super) fn named(op: Op) -> String {
    let (sign, name) = op.names();
    format!("{name} operation [{sign}]")
}
