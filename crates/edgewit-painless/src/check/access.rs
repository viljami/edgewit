//! Fields, items and methods of values, and what can be written to.

use super::{
    Checker, Want,
    calculate::{adapted, cannot_assign},
    converted,
    expression::Found,
};
use crate::{
    ast::{Expr, Kind},
    classes::{ClassId, Library},
    code::{Code, Constant, Does, Target},
    fault::{Fault, compile},
    types::Type,
};

/// Something that can be written to, the type that it holds, and whether it takes any value.
type Held = (Target, Type, bool);

/// An item of a list, a map or an array.
struct Place {
    list: Code,
    index: Code,
    /// The type of the list.
    from: Type,
    /// The type of the item.
    holds: Type,
    /// Whether the index is known to be a text before the script runs.
    is_text: bool,
}

impl Checker<'_> {
    /// `of.name`, which may be a field, a part of a name, or a type.
    pub(super) fn field(&mut self, of: &Expr, want: &Want) -> Result<Found, Fault> {
        let at = of.at;
        let Kind::Field { of, name, is_safe } = &of.kind else {
            return Err(compile(at, "illegal tree structure"));
        };
        if !want.is_read {
            let why = "not a statement: result of dot operator [.] not used";
            return Err(compile(at, why));
        }
        let (code, from) = match self.visit(of, Want::read())? {
            Found::Partial(start) => {
                let longer = format!("{start}.{name}");
                return Ok(match self.named(&longer) {
                    Some(class) => Found::Static(class),
                    None => Found::Partial(longer),
                });
            }
            Found::Static(class) => {
                if let Some(inner) = self.named(&format!("{}.{name}", class.name())) {
                    return Ok(Found::Static(inner));
                }
                let (does, of) = static_field(&class, name, at)?;
                return Ok(Found::Value(Code { at, does }, of));
            }
            Found::Value(code, from) => (code, from),
        };
        let library = self.library;
        let (does, of) = self.maybe_safe(*is_safe, code, |code| {
            let (does, of) = read(code, &from, name, at, library)?;
            let want = Want {
                to: want.to.clone().filter(|_| !is_safe),
                ..want.clone()
            };
            // What a map or a list of a known type holds is cast, not adapted.
            Ok(if from == Type::Def {
                adapted(at, does, of, &want)
            } else {
                (does, of)
            })
        })?;
        Ok(Found::Value(Code { at, does }, of))
    }

    /// `with` for `code`, or with `?.` only if it is something.
    fn maybe_safe(
        &mut self,
        is_safe: bool,
        code: Code,
        with: impl FnOnce(Code) -> Result<(Does, Type), Fault>,
    ) -> Result<(Does, Type), Fault> {
        if !is_safe {
            return with(code);
        }
        let (at, slot) = (code.at, self.scope().slot());
        let held = Code {
            at,
            does: Does::Local(slot),
        };
        let (does, of) = with(held)?;
        if of.is_primitive() {
            let mut refusal = compile(at, "Result of null safe operator must be nullable");
            refusal.at = None;
            return Err(refusal);
        }
        let rest = Box::new(Code { at, does });
        Ok((Does::Safe(Box::new(code), slot, rest), of))
    }

    pub(super) fn item(
        &mut self,
        of: &Expr,
        index: &Expr,
        at: usize,
        want: &Want,
    ) -> Result<(Code, Type), Fault> {
        if !want.is_read {
            let why = "not a statement: result of brace operator not used";
            return Err(compile(at, why));
        }
        let Place {
            list,
            index,
            from,
            holds,
            is_text,
        } = self.place(of, index, at)?;
        // Java names a text that is the key of a map as the place, for it was cast last.
        let place = if from.is_class("java.util.Map") && is_text {
            index.at
        } else {
            at
        };
        let does = Does::Item(Box::new(list), Box::new(index));
        let (does, of) = if from == Type::Def {
            adapted(at, does, holds, want)
        } else {
            (does, holds)
        };
        Ok((Code { at: place, does }, of))
    }

    /// The list, map or array `of` with an index in it, its type, and what it holds.
    fn place(&mut self, of: &Expr, index: &Expr, at: usize) -> Result<Place, Fault> {
        let (code, from) = self.value(of, Want::read())?;
        let mut is_text = false;
        let (index, holds) = match &from {
            Type::Def => (self.value(index, Want::read())?.0, Type::Def),
            Type::Array(item) => (self.typed(index, &Type::INT, false)?, (**item).clone()),
            _ if Type::class("Map").takes(&from) => {
                let (code, key) = self.value(index, Want::typed(&Type::Def))?;
                is_text = key.is_class("java.lang.String");
                let key = converted(code, &key, &Type::Def, false, false)?;
                (key, Type::Def)
            }
            _ if Type::class("List").takes(&from) => {
                let holds = found(&from, "get", 1, self.library)
                    .map_or(Type::Def, |method| method.gives.clone());
                (self.typed(index, &Type::INT, false)?, holds)
            }
            _ => {
                let why = format!("Illegal array access on type [{}].", from.name());
                return Err(compile(at, why));
            }
        };
        Ok(Place {
            list: code,
            index,
            from,
            holds,
            is_text,
        })
    }

    pub(super) fn call(&mut self, of: &Expr, want: &Want) -> Result<(Does, Type), Fault> {
        let at = of.at;
        let Kind::Call {
            of,
            name,
            given,
            is_safe,
        } = &of.kind
        else {
            return Err(compile(at, "illegal tree structure"));
        };
        let count = given.len();
        let not_found = |kind: &str, class: &Type| {
            let class = class.name();
            compile(
                at,
                format!("{kind} method [{class}, {name}/{count}] not found"),
            )
        };
        let (code, from) = match self.visit(of, Want::read())? {
            Found::Partial(name) => {
                return Err(compile(at, format!("cannot resolve symbol [{name}]")));
            }
            Found::Static(class) => {
                let method = match &class {
                    Type::Class(id) => id.of_class(name, count),
                    _ => None,
                };
                let method = method.ok_or_else(|| not_found("static", &class))?;
                let given = self.arguments(given, &method.takes)?;
                return Ok((Does::Call(method, given), method.gives.clone()));
            }
            Found::Value(code, from) => (code, from),
        };
        if from == Type::Def {
            let mut values = Vec::new();
            for value in given {
                let (value, class) = self.value(value, Want::read())?;
                if class == Type::Void {
                    let why = format!(
                        "Argument(s) cannot be of [void] type when calling method [{name}]."
                    );
                    return Err(compile(at, why));
                }
                values.push(value);
            }
            return self.maybe_safe(*is_safe, code, |code| {
                let does = Does::Dynamic(name.as_str().into(), Box::new(code), values);
                let want = Want {
                    to: want.to.clone().filter(|_| !is_safe),
                    ..want.clone()
                };
                Ok(adapted(at, does, Type::Def, &want))
            });
        }
        let method =
            found(&from, name, count, self.library).ok_or_else(|| not_found("member", &from))?;
        let given = self.arguments(given, &method.takes)?;
        self.maybe_safe(*is_safe, code, |code| {
            let mut all = vec![code];
            all.extend(given);
            Ok((Does::Call(method, all), method.gives.clone()))
        })
    }

    /// Something that a value is assigned to.
    pub(super) fn target(&mut self, to: &Expr) -> Result<Held, Fault> {
        let at = to.at;
        match &to.kind {
            Kind::Symbol(name) => {
                if let Some(class) = self.named(name) {
                    return Err(to_type(&class, at));
                }
                let variable = self.is_defined(name).then(|| self.variable(name)).flatten();
                let variable = variable
                    .ok_or_else(|| compile(at, format!("cannot resolve symbol [{name}]")))?;
                if variable.is_final {
                    return Err(compile(at, format!("Variable [{name}] is read-only.")));
                }
                Ok((Target::Local(variable.slot), variable.of, false))
            }
            Kind::Item { of, index } => {
                let place = self.place(of, index, at)?;
                let is_any = place.holds == Type::Def;
                let target = Target::Item(place.list, place.index);
                Ok((target, place.holds, is_any))
            }
            Kind::Field { of, name, is_safe } => self.field_to(of, name, *is_safe, at),
            _ => Err(cannot_assign(to)),
        }
    }

    fn field_to(&mut self, of: &Expr, name: &str, is_safe: bool, at: usize) -> Result<Held, Fault> {
        let (code, from) = match self.visit(of, Want::read())? {
            Found::Partial(start) => {
                let longer = format!("{start}.{name}");
                return Err(match self.named(&longer) {
                    Some(class) => to_type(&class, at),
                    None => compile(at, format!("cannot resolve symbol [{longer}]")),
                });
            }
            Found::Static(class) => {
                static_field(&class, name, at)?;
                let why = "invalid assignment: cannot assign a value to read-only field";
                return Err(compile(at, format!("{why} [{name}]")));
            }
            Found::Value(code, from) => (code, from),
        };
        if from != Type::Def {
            // What cannot be read cannot be written either, and is refused in the same words.
            let nothing = Code {
                at,
                does: Does::Constant(Constant::Null),
            };
            read(nothing, &from, name, at, self.library)?;
        }
        if matches!(from, Type::Array(_)) {
            let why = "invalid assignment: cannot assign a value write to read-only field [length] for an array.";
            return Err(compile(at, why));
        }
        if is_safe {
            let why = "invalid assignment: cannot assign a value to a null safe operation [?.]";
            return Err(compile(at, why));
        }
        let is_kept = |class: &str| Type::class(class).takes(&from);
        if from == Type::Def
            || (getter(&from, name, self.library).is_none() && (is_kept("Map") || is_kept("List")))
        {
            let target = Target::Member(code, name.into());
            return Ok((target, Type::Def, true));
        }
        let class = from.name();
        let why = format!("Illegal shortcut on field [{name}] for type [{class}].");
        Err(compile(at, why))
    }
}

fn to_type(class: &Type, at: usize) -> Fault {
    let class = class.name();
    let why = format!("invalid assignment: cannot write a value to a static type [{class}]");
    compile(at, why)
}

/// The method `name` of a value of type `of`.
pub(super) fn found(
    of: &Type,
    name: &str,
    count: usize,
    library: Library,
) -> Option<&'static crate::classes::Method> {
    // A number has the methods of its box.
    let class = match of {
        Type::Class(class) => *class,
        Type::Num(num) => crate::classes::named(num.names().1)?,
        Type::Bool => crate::classes::named("Boolean")?,
        _ => return None,
    };
    class.member(name, count, library)
}

/// `getName` or `isName` for a field `name`.
fn getter(of: &Type, name: &str, library: Library) -> Option<&'static crate::classes::Method> {
    let [get, is] = getters(name);
    found(of, &get, 0, library).or_else(|| found(of, &is, 0, library))
}

/// The names of the methods that stand for the field `name`.
pub(crate) fn getters(name: &str) -> [String; 2] {
    let mut letters = name.chars();
    let first = letters.next().map(|first| first.to_uppercase().to_string());
    let upper = first.unwrap_or_default() + letters.as_str();
    [format!("get{upper}"), format!("is{upper}")]
}

fn static_field(of: &Type, name: &str, at: usize) -> Result<(Does, Type), Fault> {
    let constant = match of {
        Type::Class(class) => ClassId::constant(*class, name),
        _ => None,
    };
    let Some((kept, _)) = constant else {
        let why = format!("field [{}, {name}] not found", of.name());
        return Err(compile(at, why));
    };
    let Type::Class(class) = of else {
        return Err(compile(at, "illegal tree structure"));
    };
    let constant = crate::code::Constant::Of(*class, name.into());
    Ok((Does::Constant(constant), kept.clone()))
}

/// The field `name` of `code`, whose type is `of`.
fn read(
    code: Code,
    of: &Type,
    name: &str,
    at: usize,
    library: Library,
) -> Result<(Does, Type), Fault> {
    let member = |code| Does::Member(name.into(), Box::new(code));
    if matches!(of, Type::Array(_)) {
        if name != "length" {
            let why = format!("Field [{name}] does not exist for type [{}].", of.name());
            return Err(compile(at, why));
        }
        return Ok((member(code), Type::INT));
    }
    if *of == Type::Def {
        return Ok((member(code), Type::Def));
    }
    if let Some(getter) = getter(of, name, library) {
        return Ok((Does::Call(getter, vec![code]), getter.gives.clone()));
    }
    if Type::class("Map").takes(of) {
        return Ok((member(code), Type::Def));
    }
    if Type::class("List").takes(of) {
        let Ok(index) = name.parse::<i32>() else {
            return Err(compile(at, format!("invalid list index [{name}]")));
        };
        let holds = found(of, "get", 1, library).map_or(Type::Def, |method| method.gives.clone());
        let index = Code {
            at,
            does: Does::Constant(Constant::Int(index)),
        };
        return Ok((Does::Item(Box::new(code), Box::new(index)), holds));
    }
    Err(compile(
        at,
        format!("field [{}, {name}] not found", of.name()),
    ))
}
