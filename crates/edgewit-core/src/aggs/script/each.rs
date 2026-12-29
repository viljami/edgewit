//! Loops in the condition of a monitor's trigger: `for (row in ctx.results[0].indices) { if (…) { return true } }`. No
//! script changes anything, so a loop only looks for the first entry that its body returns something for (ADR 0464).

use std::{borrow::Cow, cell::Cell};

use serde_json::Value;

use super::{
    Expr,
    condition::{TYPES, is_name},
    eval::{Failure, Scope, Val},
    parse::Parser,
    path::{self, Step},
};

/// How many entries all loops of one run look at together.
const MOST: usize = 100_000;

/// A loop, and what comes after it.
#[derive(Debug, Clone, PartialEq)]
pub struct Loop {
    /// The list, or the keys or values of an object.
    over: Vec<Step>,
    /// How many loops this one is in.
    depth: usize,
    body: Expr,
    rest: Expr,
}

/// The entries that the loops around an expression are at, the innermost first.
#[derive(Debug)]
pub(super) struct Entry<'a> {
    value: Cow<'a, Value>,
    depth: usize,
    around: Option<&'a Entry<'a>>,
}

impl<'a> Entry<'a> {
    /// That of the loop which is in `depth` others.
    pub(super) fn at(&'a self, depth: usize) -> Option<&'a Value> {
        if self.depth == depth {
            return Some(self.value.as_ref());
        }
        self.around?.at(depth)
    }
}

/// How many entries may still be looked at.
#[derive(Debug)]
pub(super) struct Budget(Cell<usize>);

impl Default for Budget {
    fn default() -> Self {
        Self(Cell::new(MOST))
    }
}

impl Budget {
    fn spend(&self) -> Result<(), Failure> {
        let left = self.0.get().checked_sub(1).ok_or(Failure::Endless)?;
        self.0.set(left);
        Ok(())
    }
}

impl Scope<'_> {
    /// What the first entry gives that the body returns something for, or else what comes after the loop.
    pub(super) fn first(&self, each: &Loop) -> Result<Val, Failure> {
        let found = path::find(self, &each.over)?;
        let is_keys = each.over.last() == Some(&Step::Keys);
        let entries: Box<dyn Iterator<Item = Cow<'_, Value>>> = match found {
            None | Some(Value::Null) => return Err(Failure::Null),
            Some(Value::Object(fields)) if is_keys => Box::new(
                fields
                    .keys()
                    .map(|key| Cow::Owned(Value::String(key.clone()))),
            ),
            Some(Value::Object(fields)) if each.over.last() == Some(&Step::Values) => {
                Box::new(fields.values().map(Cow::Borrowed))
            }
            Some(Value::Array(values)) => Box::new(values.iter().map(Cow::Borrowed)),
            Some(_) => return Err(Failure::Type),
        };
        for value in entries {
            self.budget.spend()?;
            let entry = Entry {
                value,
                depth: each.depth,
                around: self.entry,
            };
            let inside = Scope {
                entry: Some(&entry),
                ..*self
            };
            let returned = inside.eval(&each.body)?;
            if returned != Val::Null {
                return Ok(returned);
            }
        }
        self.eval(&each.rest)
    }
}

impl Parser<'_> {
    /// `(name in list) { … }` or `(type name : list) { … }` after `for`, and the statements after it.
    pub(super) fn each(&mut self) -> Option<Expr> {
        self.enter()?;
        self.eat("(").then_some(())?;
        let is_typed = TYPES.iter().any(|word| self.word(word));
        self.skip();
        let end = self
            .text
            .find(|c: char| !(is_name(c) || c.is_ascii_digit()))?;
        let (name, rest) = self.text.split_at(end);
        self.text = rest;
        if name.is_empty() || TYPES.contains(&name) || name == self.root {
            return None;
        }
        let comes = if is_typed {
            self.eat(":")
        } else {
            self.word("in")
        };
        let Expr::Ctx(over) = comes.then(|| self.choice())?? else {
            return None;
        };
        if !(self.eat(")") && self.eat("{")) {
            return None;
        }
        let depth = self.loops;
        let (open, outside) = (self.open, self.variables.clone());
        let entry = Expr::Ctx(vec![Step::Entry(depth)]);
        self.variables.as_mut()?.insert(name.to_owned(), (entry, 0));
        self.loops += 1;
        let body = self.statements()?;
        // One that always returns is no loop, which Painless refuses too.
        (self.open > open && self.eat("}")).then_some(())?;
        self.loops = depth;
        // After the last entry the script goes on, so a body that returns nothing leaves nothing open.
        (self.open, self.variables) = (open, outside);
        let rest = self.statements()?;
        self.depth -= 1;
        Some(Expr::Each(Box::new(Loop {
            over,
            depth,
            body,
            rest,
        })))
    }
}

#[cfg(test)]
mod tests;
