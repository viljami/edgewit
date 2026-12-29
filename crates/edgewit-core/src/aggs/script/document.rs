//! A script over a document's fields, such as `Math.min(params.num_terms, doc['needed'].value)`.
//! <https://docs.opensearch.org/3.10/query-dsl/term/terms-set/>

use std::collections::HashMap;

use serde_json::Value;

use super::{
    Expr, Script,
    eval::{Failure, Scope, Val},
    parse::Parser,
    path::Step,
};
use crate::{error::IndexError, json_tree::Node};

/// A script over `doc` and `params`.
#[derive(Debug, Clone, PartialEq)]
pub struct DocScript {
    pub script: Script,
    /// The fields it reads.
    pub fields: Vec<String>,
    /// Those it asks `doc.containsKey` for, which an index may not have.
    pub asked: Vec<String>,
}

impl DocScript {
    /// The script `node` of `query`, with `given` among its params.
    ///
    /// # Errors
    ///
    /// Those of [`super::parse`].
    pub fn parse(query: &str, node: &Node, given: (&str, Val)) -> Result<Self, IndexError> {
        let mut script = super::read(query, node, |source, lang| {
            let mut parser = Parser::new(source, lang);
            parser.root = "doc";
            parser.variables = Some(HashMap::new());
            parser.script()
        })?;
        script.params.insert(given.0.to_owned(), given.1);
        let (mut fields, mut asked) = (Vec::new(), Vec::new());
        script.expr.each(&mut |expr| {
            let Expr::Ctx(steps) = expr else { return };
            match steps.first() {
                Some(Step::Key(field)) => fields.push(field.clone()),
                Some(Step::Contains(field)) => asked.push(field.clone()),
                _ => {}
            }
        });
        for names in [&mut fields, &mut asked] {
            names.sort_unstable();
            names.dedup();
        }
        asked.retain(|field| !fields.contains(field));
        Ok(Self {
            script,
            fields,
            asked,
        })
    }

    /// What it gives for `doc`, an object with a list of values for each field.
    ///
    /// # Errors
    ///
    /// Why the script stopped.
    pub fn run(&self, doc: &Value) -> Result<Val, Failure> {
        Scope {
            params: &self.script.params,
            values: &[],
            lang: self.script.lang,
            ctx: doc,
            entry: None,
            budget: &super::each::Budget::default(),
        }
        .eval(&self.script.expr)
    }
}

/// The way into `doc`, whose fields are lists: `.value` is the first of them. `None` for anything that a field does not
/// have.
pub(super) fn steps(mut steps: Vec<Step>) -> Option<Vec<Step>> {
    let first = steps
        .get_mut(1)
        .filter(|step| **step == Step::Key("value".to_owned()));
    if let Some(step) = first {
        *step = Step::First;
    }
    let is_known = match steps.as_slice() {
        [Step::Key(_), Step::First, rest @ ..] => {
            matches!(rest, [] | [Step::Equals(_)])
        }
        [Step::Contains(_)] | [Step::Key(_), Step::Size | Step::IsEmpty | Step::At(_)] => true,
        _ => false,
    };
    is_known.then_some(steps)
}

impl Expr {
    /// Calls `visit` with this expression and each one in it.
    fn each(&self, visit: &mut impl FnMut(&Self)) {
        visit(self);
        match self {
            Self::Not(inner) | Self::Neg(inner) => inner.each(visit),
            Self::Binary(_, left, right) => {
                left.each(visit);
                right.each(visit);
            }
            Self::Choice(condition, then, otherwise) => {
                condition.each(visit);
                then.each(visit);
                otherwise.each(visit);
            }
            Self::Math(_, args) | Self::Moving(_, args) => {
                for arg in args {
                    arg.each(visit);
                }
            }
            // Only conditions have loops.
            Self::Each(_) | Self::Literal(_) | Self::Param(_) | Self::Ctx(_) | Self::Values => {}
        }
    }
}

#[cfg(test)]
mod tests;
