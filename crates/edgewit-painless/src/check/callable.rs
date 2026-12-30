//! Functions of the script, lambdas, and references to methods.

use std::sync::Arc;

use super::{Checker, cannot_cast, scope::Scope, steps::Around};
use crate::{
    ast::{Expr, Lambda},
    classes::{Library, Method, imported},
    code::{Code, Does, Referred},
    fault::{Fault, compile},
    types::{Type, cast},
};

impl Checker<'_> {
    /// `name(…)`: a function of the script.
    pub(super) fn own_call(
        &mut self,
        name: &str,
        given: &[Expr],
        at: usize,
    ) -> Result<(Does, Type), Fault> {
        let count = given.len();
        let Some(own) = self.own(name, count, self.functions.len()) else {
            if let Some(method) = imported(name, count, self.library) {
                let given = self.arguments(given, &method.takes)?;
                return Ok((Does::Call(method, given), method.gives.clone()));
            }
            let why = format!(
                "Unknown call [{name}] with [[{}]] arguments.",
                vec!["?"; count].join(", ")
            );
            return Err(compile(at, why));
        };
        let (takes, result) = self.heads[own].clone();
        Ok((Does::Own(own, self.arguments(given, &takes)?), result))
    }

    /// A lambda for `to`, or for whatever a method takes that is only known when the script runs.
    pub(super) fn lambda(
        &mut self,
        lambda: &Lambda,
        at: usize,
        to: Option<&Type>,
    ) -> Result<(Does, Type), Fault> {
        let stands_for = to.filter(|to| **to != Type::Def);
        let method = stands_for.map(|to| functional(to, at)).transpose()?;
        if let (Some(method), Some(to)) = (method, to)
            && method.takes.len() != lambda.takes.len()
        {
            let (name, class) = (method.name, to.name());
            let mut refusal = compile(
                at,
                format!("Incorrect number of parameters for [{name}] in [{class}]"),
            );
            refusal.at = None;
            return Err(refusal);
        }
        let mut takes = Vec::new();
        for (place, (class, _)) in lambda.takes.iter().enumerate() {
            takes.push(match (class, method) {
                (Some(class), _) => self
                    .named(class)
                    .ok_or_else(|| compile(at, format!("cannot resolve type [{class}]")))?,
                (None, Some(method)) => method.takes[place].clone(),
                (None, None) => Type::Def,
            });
        }
        let gives = match method {
            Some(method) if method.gives != Type::Void => method.gives.clone(),
            _ => Type::Def,
        };
        let mut scope = Scope::new(gives, true);
        for ((_, name), of) in lambda.takes.iter().zip(&takes) {
            if self.is_defined(name) || scope.find(name).is_some() {
                return Err(super::scope::twice(name, at));
            }
            scope.define(name, of.clone(), true);
        }
        if lambda.body.statements.is_empty() {
            return Err(compile(at, "cannot generate empty lambda"));
        }
        self.scopes.push(scope);
        let (steps, ends) = self.block(&lambda.body, Around::script())?;
        let scope = self.scopes.pop().unwrap_or_default();
        if !ends.is_method() {
            return Err(compile(at, "not all paths return a value for lambda"));
        }
        let captured = scope.captures.iter().map(|(there, _)| *there).collect();
        let body = Arc::new(scope.body("lambda", takes, steps));
        let of = stands_for.cloned().unwrap_or(Type::Def);
        Ok((Does::Lambda(body, captured), of))
    }

    /// `String::length`, `this::own`, `ArrayList::new`, `list::add`.
    pub(super) fn reference(
        &mut self,
        of: &str,
        name: &str,
        at: usize,
        to: Option<&Type>,
    ) -> Result<(Does, Type), Fault> {
        let stands_for = to.filter(|to| **to != Type::Def);
        let gives = stands_for.cloned().unwrap_or(Type::Def);
        let class = self.named(of);
        if class.is_none() && of != "this" {
            if of.ends_with(']') {
                return Err(compile(at, format!("Not a type [{of}].")));
            }
            let Some(variable) = self.variable(of) else {
                let why = format!("variable [{of}] is not defined");
                return Err(compile(at, why));
            };
            if let (Some(to), true) = (stands_for, variable.of != Type::Def) {
                let method = functional_reference(to, of, name, at)?;
                referred(&variable.of, name, method, to, at, (true, self.library))?;
            }
            let value = Code {
                at,
                does: Does::Local(variable.slot),
            };
            return Ok((Does::Bound(Box::new(value), name.into()), gives));
        }
        let referred = match (class, stands_for) {
            (Some(Type::Array(item)), _) if name == "new" => Referred::Array(*item),
            (class, Some(to)) => {
                let method = functional_reference(to, of, name, at)?;
                match class {
                    Some(class) => referred(&class, name, method, to, at, (false, self.library))?,
                    None => self.own_reference(name, method, to, at)?,
                }
            }
            (Some(class), None) => Referred::Open(class, name.into()),
            (None, None) => {
                let mut functions = self.functions.iter();
                let own = functions.position(|function| function.name == name);
                let own = own.ok_or_else(|| {
                    compile(at, format!("function reference [this::{name}] not found"))
                })?;
                Referred::Own(own)
            }
        };
        Ok((Does::Reference(referred), gives))
    }

    fn own_reference(
        &self,
        name: &str,
        method: &Method,
        to: &Type,
        at: usize,
    ) -> Result<Referred, Fault> {
        let count = method.takes.len();
        let Some(own) = self.own(name, count, self.functions.len()) else {
            let why = format!(
                "function reference [this::{name}/{count}] matching [{}, {}/{count}] not found",
                to.name(),
                method.name
            );
            return Err(compile(at, why));
        };
        let (takes, gives) = &self.heads[own];
        fits(method, takes, gives, at)?;
        Ok(Referred::Own(own))
    }
}

/// The method `name` of `of` that stands for `method` of `to`; `is_bound` when its object is known.
fn referred(
    of: &Type,
    name: &str,
    method: &Method,
    to: &Type,
    at: usize,
    (is_bound, library): (bool, Library),
) -> Result<Referred, Fault> {
    let count = method.takes.len();
    let Type::Class(class) = of else {
        return Err(not_referred(of, name, method, to, at));
    };
    let known = if name == "new" {
        class.maker(count)
    } else {
        class.of_class(name, count)
    };
    if let Some(known) = known {
        fits(method, &known.takes, &known.gives, at)?;
        return Ok(Referred::Static(known));
    }
    let own = count.checked_sub(usize::from(!is_bound));
    let member = own.and_then(|count| class.member(name, count, library));
    let member = member.ok_or_else(|| not_referred(of, name, method, to, at))?;
    let mut takes = member.takes.clone();
    if !is_bound {
        takes.insert(0, of.clone());
    }
    fits(method, &takes, &member.gives, at)?;
    Ok(Referred::Member(member))
}

fn not_referred(of: &Type, name: &str, method: &Method, to: &Type, at: usize) -> Fault {
    let (count, class) = (method.takes.len(), of.name());
    let why = format!(
        "function reference [{class}::{name}/{count}] matching [{}, {}/{count}] not found",
        to.name(),
        method.name
    );
    compile(at, why)
}

/// Whether what `method` gets can be given on, and what comes back can be given back.
fn fits(method: &Method, takes: &[Type], gives: &Type, at: usize) -> Result<(), Fault> {
    let refuse = |why| cannot_cast(at, why);
    for (from, to) in method.takes.iter().zip(takes) {
        cast(from, to, false, true).map_err(refuse)?;
    }
    if method.gives != Type::Void && *gives != Type::Void {
        cast(gives, &method.gives, false, true).map_err(refuse)?;
    }
    Ok(())
}

/// The method that a lambda for `to` stands for.
fn functional(to: &Type, at: usize) -> Result<&'static Method, Fault> {
    let method = match to {
        Type::Class(class) => class.lambda(),
        _ => None,
    };
    method.ok_or_else(|| {
        let class = to.name();
        let why = format!("Cannot pass lambda to [{class}], not a functional interface");
        compile(at, why)
    })
}

fn functional_reference(
    to: &Type,
    of: &str,
    name: &str,
    at: usize,
) -> Result<&'static Method, Fault> {
    functional(to, at).map_err(|_| {
        let class = to.name();
        let why = format!(
            "cannot convert function reference [{of}::{name}] to a non-functional interface [{class}]"
        );
        compile(at, why)
    })
}
