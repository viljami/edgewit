//! The variables that can be seen from a place in a script.

use super::Checker;
use crate::{
    code::{Body, Step},
    fault::{Fault, compile},
    types::Type,
};

#[derive(Debug, Clone)]
pub(super) struct Variable {
    name: String,
    pub slot: usize,
    pub of: Type,
    pub is_final: bool,
}

/// The variables of the script, a function or a lambda.
#[derive(Debug)]
pub(super) struct Scope {
    pub gives: Type,
    variables: Vec<Variable>,
    slots: usize,
    is_lambda: bool,
    /// The variables around a lambda that it uses: their slots there, and here.
    pub captures: Vec<(usize, usize)>,
    /// Which slots are looked at.
    used: Vec<usize>,
}

impl Default for Scope {
    fn default() -> Self {
        Self::new(Type::Def, false)
    }
}

impl Scope {
    pub fn new(gives: Type, is_lambda: bool) -> Self {
        Self {
            gives,
            variables: Vec::new(),
            slots: 0,
            is_lambda,
            captures: Vec::new(),
            used: Vec::new(),
        }
    }

    /// A slot that no name stands for.
    pub fn slot(&mut self) -> usize {
        self.slots += 1;
        self.slots - 1
    }

    pub fn define(&mut self, name: &str, of: Type, is_final: bool) -> usize {
        let slot = self.slot();
        self.variables.push(Variable {
            name: name.to_owned(),
            slot,
            of,
            is_final,
        });
        slot
    }

    pub fn find(&self, name: &str) -> Option<&Variable> {
        self.variables.iter().find(|variable| variable.name == name)
    }

    /// Which of the first `count` variables are looked at.
    pub fn used(&self, count: usize) -> Vec<bool> {
        (0..count).map(|slot| self.used.contains(&slot)).collect()
    }

    pub fn body(self, name: &str, takes: Vec<Type>, steps: Vec<Step>) -> Body {
        Body {
            name: name.to_owned(),
            takes,
            gives: self.gives,
            captures: self.captures.iter().map(|(_, here)| *here).collect(),
            slots: self.slots,
            steps,
        }
    }
}

pub(super) fn twice(name: &str, at: usize) -> Fault {
    compile(at, format!("variable [{name}] is already defined"))
}

impl Checker<'_> {
    pub(super) fn scope(&mut self) -> &mut Scope {
        if self.scopes.is_empty() {
            self.scopes.push(Scope::default());
        }
        let last = self.scopes.len() - 1;
        &mut self.scopes[last]
    }

    pub(super) fn define(
        &mut self,
        name: &str,
        of: Type,
        is_final: bool,
        at: usize,
    ) -> Result<usize, Fault> {
        if self.is_defined(name) {
            return Err(twice(name, at));
        }
        Ok(self.scope().define(name, of, is_final))
    }

    /// Runs `check` and forgets the variables that it defines.
    pub(super) fn inside<T>(
        &mut self,
        check: impl FnOnce(&mut Self) -> Result<T, Fault>,
    ) -> Result<T, Fault> {
        let before = self.scope().variables.len();
        let result = check(self)?;
        self.scope().variables.truncate(before);
        Ok(result)
    }

    /// Whether `name` is a variable here or around the lambdas that the place is in.
    pub(super) fn is_defined(&self, name: &str) -> bool {
        for scope in self.scopes.iter().rev() {
            if scope.find(name).is_some() {
                return true;
            }
            if !scope.is_lambda {
                break;
            }
        }
        false
    }

    /// The variable `name`, taken into every lambda between it and the place.
    pub(super) fn variable(&mut self, name: &str) -> Option<Variable> {
        let depth = self.scopes.len().checked_sub(1)?;
        let found = self.variable_at(name, depth)?;
        self.scopes[depth].used.push(found.slot);
        Some(found)
    }

    fn variable_at(&mut self, name: &str, depth: usize) -> Option<Variable> {
        if let Some(found) = self.scopes[depth].find(name) {
            return Some(found.clone());
        }
        if !self.scopes[depth].is_lambda {
            return None;
        }
        let outer = self.variable_at(name, depth.checked_sub(1)?)?;
        self.scopes[depth - 1].used.push(outer.slot);
        let scope = &mut self.scopes[depth];
        // The first variables are forgotten last, so one that is taken in stays for the whole lambda.
        let slot = scope.slot();
        let variable = Variable {
            slot,
            is_final: true,
            ..outer
        };
        scope.variables.insert(0, variable.clone());
        scope.captures.push((outer.slot, slot));
        Some(variable)
    }
}
