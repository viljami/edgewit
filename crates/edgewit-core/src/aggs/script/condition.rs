//! The condition of a monitor's trigger (ADR 0195): a script over `ctx`, the result of the monitor's search and what is
//! around it.

use std::collections::HashMap;

use serde_json::Value;

use super::{
    Expr, Lang, document,
    each::Budget,
    eval::{Failure, Scope, Val},
    parse::Parser,
    path::Step,
};

/// What a condition finds in `ctx`.
const CTX: &[&str] = &[
    "alert",
    "error",
    "monitor",
    "periodEnd",
    "periodStart",
    "results",
    "trigger",
];

/// The types a variable can be declared with.
pub(super) const TYPES: &[&str] = &[
    "def", "boolean", "int", "long", "float", "double", "String", "Map", "List",
];

/// A condition that was understood.
#[derive(Debug, Clone, PartialEq)]
pub struct Condition(Expr);

impl Condition {
    /// The condition `source`; `None` when it is outside what Edgewit runs.
    #[must_use]
    pub fn parse(source: &str) -> Option<Self> {
        let mut parser = Parser::new(source, Lang::Painless);
        parser.variables = Some(HashMap::new());
        parser.script().map(Self)
    }

    /// Whether it holds for `ctx`. A path that returns nothing is a no, as in Painless.
    ///
    /// # Errors
    ///
    /// Why the script stopped, such as a comparison with a value that is not there.
    pub fn holds(&self, ctx: &Value) -> Result<bool, Failure> {
        let scope = Scope {
            params: &HashMap::new(),
            values: &[],
            lang: Lang::Painless,
            ctx,
            entry: None,
            budget: &Budget::default(),
        };
        match scope.eval(&self.0)? {
            Val::Bool(holds) => Ok(holds),
            Val::Null => Ok(false),
            _ => Err(Failure::Type),
        }
    }
}

impl Parser<'_> {
    /// Whether a declaration comes next: a type and a name.
    pub(super) fn declares(&mut self) -> bool {
        self.skip();
        let mut words = self.text.split_whitespace();
        let is_type = words.next().is_some_and(|word| TYPES.contains(&word));
        is_type && words.next().is_some_and(|word| word.starts_with(is_name))
    }

    /// `def name = value;`. The value takes the place of the name wherever that is read, which is the same, because no
    /// script changes anything.
    pub(super) fn declaration(&mut self) -> Option<()> {
        TYPES.iter().find(|word| self.word(word))?;
        self.skip();
        let end = self
            .text
            .find(|c: char| !(is_name(c) || c.is_ascii_digit()));
        let (name, rest) = self.text.split_at(end?);
        self.text = rest;
        let before = self.parts;
        let value = self.eat("=").then(|| self.choice())??;
        let parts = self.parts - before;
        if !self.eat(";") || TYPES.contains(&name) || name == self.root {
            return None;
        }
        self.variables
            .as_mut()?
            .insert(name.to_owned(), (value, parts));
        Some(())
    }

    /// What `word` starts, how many parts that has, and the rest of the word, when it is `ctx` or a variable of a
    /// condition.
    pub(super) fn known<'w>(&self, word: &'w str) -> Option<(Expr, usize, &'w str)> {
        let (first, rest) = word.split_once('.').unwrap_or((word, ""));
        let (expr, parts) = match self.variables.as_ref()?.get(first) {
            Some(known) => known.clone(),
            None if first == self.root => (Expr::Ctx(Vec::new()), 0),
            None => return None,
        };
        Some((expr, parts, rest))
    }

    /// `expr`, which has `parts`, followed by the path that begins with the names `rest`.
    pub(super) fn path(&mut self, expr: Expr, parts: usize, rest: &str) -> Option<Expr> {
        self.add(parts)?;
        let mut steps = Vec::new();
        self.names(rest, &mut steps)?;
        loop {
            let next = self.text.trim_start();
            let after_dot = next.strip_prefix("?.").or_else(|| next.strip_prefix('.'));
            if let Some(text) = after_dot.filter(|text| text.starts_with(is_name)) {
                let end = text.find(|c: char| !(is_name(c) || c.is_ascii_digit() || c == '.'));
                let (names, rest) = text.split_at(end.unwrap_or(text.len()));
                self.text = rest;
                self.names(names, &mut steps)?;
            } else if self.eat("[") {
                steps.push(self.key_or_index()?);
                if !self.eat("]") {
                    return None;
                }
            } else {
                break;
            }
        }
        match expr {
            Expr::Ctx(mut before) => {
                before.append(&mut steps);
                if self.root == "doc" {
                    return document::steps(before).map(Expr::Ctx);
                }
                let is_there = |name: &String| CTX.contains(&name.as_str());
                let known = match before.first() {
                    Some(Step::Key(name)) => is_there(name),
                    Some(Step::Entry(_)) => true,
                    _ => false,
                };
                let end = before.len().saturating_sub(1);
                // Only a loop can do something with the values of an object.
                let known = known && !before[..end].contains(&Step::Values);
                known.then_some(Expr::Ctx(before))
            }
            expr if steps.is_empty() => Some(expr),
            _ => None,
        }
    }

    /// The steps that `names`, with dots between them, are; the last may be a method, whose arguments come next.
    fn names(&mut self, names: &str, steps: &mut Vec<Step>) -> Option<()> {
        if names.is_empty() {
            return Some(());
        }
        let mut names = names.split('.').peekable();
        while let Some(name) = names.next() {
            self.add(1)?;
            let is_method = names.peek().is_none() && self.text.starts_with('(');
            steps.push(match name {
                "" => return None,
                "length" if !is_method => Step::Size,
                _ if is_method => self.method(name)?,
                _ => Step::Key(name.to_owned()),
            });
        }
        Some(())
    }

    fn method(&mut self, name: &str) -> Option<Step> {
        self.eat("(").then_some(())?;
        let step = match name {
            "size" | "length" => Step::Size,
            "isEmpty" => Step::IsEmpty,
            "keySet" => Step::Keys,
            "values" => Step::Values,
            "get" => self.key_or_index()?,
            "containsKey" | "contains" => Step::Contains(self.quoted()?),
            "equals" => Step::Equals(self.quoted()?),
            _ => return None,
        };
        self.eat(")").then_some(step)
    }

    /// The name of a variable whose text is the key, such as the one of a loop over `keySet()`.
    fn key_of_entry(&mut self) -> Option<Step> {
        let is_part = |c: char| is_name(c) || c.is_ascii_digit();
        let end = self.text.find(|c: char| !is_part(c))?;
        let (name, rest) = self.text.split_at(end);
        self.text = rest;
        match self.variables.as_ref()?.get(name) {
            Some((Expr::Ctx(steps), parts)) => {
                let (steps, parts) = (steps.clone(), *parts);
                self.add(parts)?;
                Some(Step::By(steps))
            }
            Some((Expr::Literal(Val::Text(name)), _)) => Some(Step::Key(name.to_string())),
            _ => None,
        }
    }

    fn key_or_index(&mut self) -> Option<Step> {
        if let Some(name) = self.quoted() {
            return Some(Step::Key(name));
        }
        self.skip();
        if self.text.starts_with(is_name) {
            return self.key_of_entry();
        }
        let is_negative = self.eat("-");
        let end = self.text.find(|c: char| !c.is_ascii_digit())?;
        let (digits, rest) = self.text.split_at(end);
        self.text = rest;
        let index: i64 = digits.parse().ok()?;
        Some(Step::At(if is_negative { -index } else { index }))
    }
}

pub(super) fn is_name(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

#[cfg(test)]
mod tests;
