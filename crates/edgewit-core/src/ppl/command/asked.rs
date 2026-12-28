//! The searches in brackets of the expressions of a command (ADR 0447).

use super::{
    Command,
    named::{Known, select},
};
use crate::{
    ppl::{subsearch::Subsearch, table::within::answer},
    sql::{
        expression::{Expr, Join},
        filter::parts,
        parser::Item,
    },
};

/// What stands before the name of a field of the rows around a search in brackets, among those of the search.
pub const AROUND: char = '<';

impl Command {
    /// The expressions that a search in brackets can stand in.
    fn asking(&self) -> Vec<&Expr> {
        match self {
            Self::Where(condition) => vec![condition],
            Self::Eval(fields) => fields.iter().map(|(_, expr)| expr).collect(),
            Self::Stats(select) => {
                let columns = select.columns.named().iter();
                let computed = columns.filter_map(|column| match &column.item {
                    Item::Expression(computed) => Some(&computed.expr),
                    Item::Field(_) => None,
                });
                computed.collect()
            }
            _ => Vec::new(),
        }
    }

    /// The searches in brackets that its expressions ask, without those that stand in another.
    #[must_use]
    pub fn subsearches(&self) -> Vec<&Subsearch> {
        let mut found = Vec::new();
        for expr in self.asking() {
            expr.subsearches(&mut found);
        }
        found
    }

    /// The same, those that are equal once.
    #[must_use]
    pub fn asked(&self) -> Vec<Subsearch> {
        let mut found: Vec<Subsearch> = Vec::new();
        for search in self.subsearches() {
            if !found.contains(search) {
                found.push(search.clone());
            }
        }
        found
    }

    /// The command with the fields of the answers in the place of `searches`.
    #[must_use]
    pub fn numbered(self, searches: &[Subsearch]) -> Self {
        self.told(&|search| {
            let number = searches.iter().position(|other| other == search);
            number.map(answer)
        })
    }

    /// Whether it has a search in brackets in an expression.
    #[must_use]
    pub fn asks(&self) -> bool {
        !self.subsearches().is_empty()
    }

    /// An `eval` for each field of this one.
    #[must_use]
    pub fn each_apart(self) -> Vec<Self> {
        match self {
            Self::Eval(fields) => fields
                .into_iter()
                .map(|field| Self::Eval(vec![field]))
                .collect(),
            other => vec![other],
        }
    }

    /// A condition as two, the first of which reads no field of the rows around a search in brackets.
    #[must_use]
    pub fn own_first(self) -> Vec<Self> {
        let Self::Where(condition) = &self else {
            return vec![self];
        };
        let is_own = |part: &&Expr| Self::Where((*part).clone()).read_around().is_empty();
        let (own, both): (Vec<&Expr>, Vec<_>) =
            parts(condition, Join::And).into_iter().partition(is_own);
        let all = |parts: Vec<&Expr>| {
            let parts = parts.into_iter().cloned();
            parts.reduce(|left, right| Expr::Join(Join::And, Box::new(left), Box::new(right)))
        };
        let conditions = [all(own), all(both)].into_iter().flatten();
        conditions.map(Self::Where).collect()
    }

    /// The command with what `other` gives for a search in brackets in the place of it.
    #[must_use]
    pub fn told(mut self, other: &dyn Fn(&Subsearch) -> Option<Expr>) -> Self {
        let told = |expr: &Expr| {
            expr.replaced(&|part| match part {
                Expr::Search(search) => other(search),
                _ => None,
            })
        };
        match &mut self {
            Self::Where(condition) => *condition = told(condition),
            Self::Eval(fields) => {
                for (_, expr) in fields {
                    *expr = told(expr);
                }
            }
            Self::Stats(stats) => select(stats, &told),
            _ => {}
        }
        self
    }

    /// The command, of a search in brackets, with each field that is not its own under the name that `around` gives it.
    #[must_use]
    pub fn around(self, around: Known) -> Self {
        let made: Vec<String> = match &self {
            Self::Where(_) => Vec::new(),
            Self::Eval(fields) => fields.iter().map(|(name, _)| name.clone()).collect(),
            _ => return self,
        };
        self.known(&|name| {
            let name = around(name).filter(|_| !made.iter().any(|made| made == name))?;
            Some(format!("{AROUND}{name}"))
        })
    }

    /// The fields that it reads of the rows around it, by their names there.
    #[must_use]
    pub fn read_around(&self) -> Vec<String> {
        let mut names = Vec::new();
        for expr in self.asking() {
            expr.fields(&mut names);
        }
        let names = names.iter().filter_map(|name| name.strip_prefix(AROUND));
        names.map(str::to_owned).collect()
    }
}

#[cfg(test)]
mod tests;
