//! `graphlookup staff start=boss edge=boss-->name [maxDepth=0] [depthField=d] [supportArray=false] [batchMode=false]
//! [usePIT=false] [filter=(pay > 20)] as chain` (ADR 0417).

use serde_json::Value;

use super::{Command, Parser, Query};
use crate::{
    ppl::command::{Graph, Start},
    sql::{SqlError, expression::Expr},
};

impl Parser {
    /// The command, whose name was read; only with `is_first` it brings its own values.
    pub(super) fn graph(&mut self, is_first: bool) -> Result<Command, SqlError> {
        let mut search = Query::of_index(self.name()?);
        self.keyword("start")?;
        self.symbol("=")?;
        let start = if !is_first {
            Start::Field(self.name()?)
        } else if self.take_symbol("(") {
            let values = self.list(Self::constant)?;
            self.symbol(")")?;
            Start::Values(values)
        } else {
            Start::Values(vec![self.constant()?])
        };
        self.keyword("edge")?;
        self.symbol("=")?;
        let (from, is_both) = self.edge()?;
        let mut graph = Graph {
            to: self.name()?,
            search: Query::of_index(String::new()),
            start,
            from,
            is_both,
            steps: 0,
            depth: None,
            is_batch: false,
            name: String::new(),
        };
        while !self.take_keyword("as") {
            if self.option("maxDepth")? {
                graph.steps = u64::try_from(self.whole()?).unwrap_or(0);
            } else if self.option("depthField")? {
                graph.depth = Some(self.name()?);
            } else if self.option("batchMode")? {
                graph.is_batch = self.flag()?;
            } else if self.option("supportArray")? || self.option("usePIT")? {
                // Lists are always followed, and every document is read.
                self.flag()?;
            } else if self.option("filter")? {
                self.symbol("(")?;
                search.filter = Some(self.expression()?);
                self.symbol(")")?;
            } else {
                return Err(self.unexpected());
            }
        }
        graph.name = self.name()?;
        graph.search = search;
        Ok(Command::Graph(Box::new(graph)))
    }

    /// `boss-->` or `boss<->`, and whether it goes both ways.
    fn edge(&mut self) -> Result<(String, bool), SqlError> {
        let name = self.name()?;
        // A name may have `-` in it.
        if let Some(name) = name.strip_suffix("--").filter(|_| self.take_symbol(">")) {
            return Ok((name.to_owned(), false));
        }
        let is_both = self.take_symbol("<");
        if !is_both {
            self.symbol("-")?;
        }
        self.symbol("->")?;
        Ok((name, is_both))
    }

    /// A text, a number or a flag.
    fn constant(&mut self) -> Result<Value, SqlError> {
        let at = self.at;
        match self.expression()? {
            Expr::Literal(value) if !value.is_null() => Ok(value),
            _ => {
                self.at = at;
                Err(self.unexpected())
            }
        }
    }
}

#[cfg(test)]
mod tests;
