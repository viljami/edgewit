//! Finds the type of every expression, and refuses what Painless refuses before a script runs.
//!
//! The order of the checks and their messages are those of OpenSearch 3.10.1's semantic analysis.

use std::sync::Arc;

use crate::{
    ast,
    classes::Library,
    code::{Body, Code, Does},
    fault::{Fault, compile},
    types::{Cast, Type, cast},
};

mod access;
mod calculate;
mod callable;
mod expression;
mod scope;
mod steps;

pub(crate) use access::getters;
use scope::Scope;

/// What a script gets to work with, and what it has to give.
#[derive(Debug, Clone)]
pub struct Context {
    /// The variables that it starts with.
    pub variables: Vec<(&'static str, Type)>,
    pub gives: Type,
    /// How many of its variables are arguments in the class that OpenSearch makes of it, which one error counts.
    pub arguments: usize,
    /// Whose classes and methods it has besides those of every script.
    pub library: Library,
}

/// A script that can run.
#[derive(Debug)]
pub struct Checked {
    pub body: Arc<Body>,
    /// The functions of the script.
    pub functions: Vec<Arc<Body>>,
    /// Which of the variables the script looks at.
    pub uses: Vec<bool>,
    /// Where its statements start, in order.
    pub starts: Vec<usize>,
    pub library: Library,
}

/// What the place of an expression asks of it.
#[derive(Debug, Clone, Default)]
struct Want {
    to: Option<Type>,
    is_explicit: bool,
    /// Whether its result is used at all.
    is_read: bool,
}

impl Want {
    fn read() -> Self {
        Self {
            is_read: true,
            ..Self::default()
        }
    }

    fn typed(to: &Type) -> Self {
        Self {
            to: Some(to.clone()),
            is_read: true,
            is_explicit: false,
        }
    }
}

struct Checker<'a> {
    functions: &'a [ast::Function],
    /// What each function takes and gives.
    heads: Vec<(Vec<Type>, Type)>,
    /// The script or function that is read, then the lambdas around the place.
    scopes: Vec<Scope>,
    /// Where the statements read so far start.
    starts: Vec<usize>,
    library: Library,
}

/// Checks `script` for `context`.
///
/// # Errors
///
/// The first thing that Painless refuses.
pub fn check(script: &ast::Script, context: &Context) -> Result<Checked, Fault> {
    let mut checker = Checker {
        functions: &script.functions,
        heads: Vec::new(),
        scopes: Vec::new(),
        starts: Vec::new(),
        library: context.library,
    };
    checker.heads()?;
    let mut functions = Vec::new();
    for (at, function) in script.functions.iter().enumerate() {
        functions.push(Arc::new(checker.function(function, at)?));
    }
    let mut scope = Scope::new(context.gives.clone(), false);
    for (name, of) in &context.variables {
        scope.define(name, of.clone(), false);
    }
    if script.body.statements.is_empty() {
        return Err(empty(0, "execute", context.arguments));
    }
    checker.scopes.push(scope);
    let (steps, _) = checker.block(&script.body, steps::Around::script())?;
    let scope = checker.scopes.pop().unwrap_or_default();
    let takes: Vec<Type> = context.variables.iter().map(|(_, of)| of.clone()).collect();
    let uses = scope.used(takes.len());
    let body = Arc::new(scope.body("execute", takes, steps));
    checker.starts.sort_unstable();
    Ok(Checked {
        starts: checker.starts,
        library: context.library,
        body,
        functions,
        uses,
    })
}

impl Checker<'_> {
    /// The type that the script calls `name`.
    fn named(&self, name: &str) -> Option<Type> {
        Type::named(name).filter(|of| of.is_in(self.library))
    }

    /// Reads what every function takes and gives, since each may call the others.
    fn heads(&mut self) -> Result<(), Fault> {
        for (at, function) in self.functions.iter().enumerate() {
            let key = format!("{}/{}", function.name, function.takes.len());
            let refuse = |why: String| {
                let why = format!("invalid function definition: {why}");
                compile(function.at, why)
            };
            if self.own(&function.name, function.takes.len(), at).is_some() {
                return Err(refuse(format!("found duplicate function [{key}].")));
            }
            let gives = self.named(&function.gives).ok_or_else(|| {
                let class = &function.gives;
                refuse(format!(
                    "return type [{class}] not found for function [{key}]"
                ))
            })?;
            let mut takes = Vec::new();
            for (class, _) in &function.takes {
                takes.push(self.named(class).ok_or_else(|| {
                    refuse(format!(
                        "parameter type [{class}] not found for function [{key}]"
                    ))
                })?);
            }
            self.heads.push((takes, gives));
        }
        Ok(())
    }

    /// The function `name` with `count` arguments among the first `until`.
    fn own(&self, name: &str, count: usize, until: usize) -> Option<usize> {
        let mut functions = self.functions[..until].iter();
        functions.position(|function| function.name == name && function.takes.len() == count)
    }

    fn function(&mut self, function: &ast::Function, at: usize) -> Result<Body, Fault> {
        let (takes, gives) = self.heads[at].clone();
        let mut scope = Scope::new(gives.clone(), false);
        for ((_, name), of) in function.takes.iter().zip(&takes) {
            if scope.find(name).is_some() {
                return Err(scope::twice(name, function.at));
            }
            scope.define(name, of.clone(), false);
        }
        let body = function.body.as_ref();
        let Some(body) = body.filter(|body| !body.statements.is_empty()) else {
            return Err(empty(function.at, &function.name, takes.len()));
        };
        self.scopes.push(scope);
        let (steps, ends) = self.block(body, steps::Around::script())?;
        let scope = self.scopes.pop().unwrap_or_default();
        if !ends.is_method() && gives != Type::Void {
            let why = "not all paths provide a return value for";
            return Err(invalid(function.at, why, &function.name, takes.len()));
        }
        Ok(scope.body(&function.name, takes, steps))
    }

    /// `of` as a value of type `to`.
    fn typed(&mut self, of: &ast::Expr, to: &Type, is_internal: bool) -> Result<Code, Fault> {
        self.wanted(of, Want::typed(to), is_internal)
    }

    fn wanted(&mut self, of: &ast::Expr, want: Want, is_internal: bool) -> Result<Code, Fault> {
        let is_explicit = want.is_explicit;
        let to = want.to.clone().unwrap_or(Type::Def);
        let (code, from) = self.value(of, want)?;
        converted(code, &from, &to, is_explicit, is_internal)
    }
}

/// `code` of type `from` with the cast to `to`.
fn converted(
    code: Code,
    from: &Type,
    to: &Type,
    is_explicit: bool,
    is_internal: bool,
) -> Result<Code, Fault> {
    let at = code.at;
    let cast = cast(from, to, is_explicit, is_internal).map_err(|why| cannot_cast(at, why))?;
    // Java makes another number of a constant before the script runs.
    if let Some(Cast::Number(num)) = &cast
        && let (Does::Constant(_), _) | (Does::Placed(_), false) = (&code.does, is_explicit)
        && let Some(of) = calculate::constant(&code)
        && let Some(number) = of.number_as(*num).constant()
    {
        let does = Does::Constant(number);
        return Ok(Code { at, does });
    }
    Ok(match cast {
        Some(cast) => Code {
            at,
            does: Does::Cast(cast, Box::new(code)),
        },
        None => code,
    })
}

/// The refusal of the function `name`, which takes `count` values.
fn invalid(at: usize, why: &str, name: &str, count: usize) -> Fault {
    let end = format!("function [{name}] with [{count}] parameters");
    compile(at, format!("invalid function definition: {why} {end}"))
}

/// The refusal of a function that does nothing.
fn empty(at: usize, name: &str, count: usize) -> Fault {
    invalid(at, "found no statements for", name, count)
}

/// The refusal of a cast.
fn cannot_cast(at: usize, why: String) -> Fault {
    let mut fault = compile(at, why);
    fault.class = "ClassCastException";
    fault
}
