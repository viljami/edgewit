//! `foreach` (ADR 0416): an `eval` once for each of several fields, or for each value of a list.

use super::{Command, Parser, invalid};
use crate::{
    ppl::command::{Foreach, Over},
    sql::{SqlError, lexer::Token},
};

/// The options that give a placeholder another name, and that placeholder.
const NAMES: &[(&str, &str)] = &[
    ("fieldstr", "FIELD"),
    ("matchstr", "MATCHSTR"),
    ("matchseg1", "MATCHSEG1"),
    ("matchseg2", "MATCHSEG2"),
    ("matchseg3", "MATCHSEG3"),
    ("itemstr", "ITEM"),
    ("iterstr", "ITER"),
];

impl Parser {
    /// `[mode=multifield] [fieldstr=F] a* b [eval <<FIELD>> = <<FIELD>> * 2]`.
    pub(super) fn foreach(&mut self) -> Result<Command, SqlError> {
        let mut mode = None;
        let mut names = Vec::new();
        'options: loop {
            if self.option("mode")? {
                mode = Some(self.name()?);
                continue;
            }
            for (option, placeholder) in NAMES {
                if self.option(option)? {
                    let name = match self.text() {
                        Ok(text) => text,
                        Err(_) => self.name()?,
                    };
                    names.push(((*placeholder).to_owned(), name));
                    continue 'options;
                }
            }
            break;
        }
        let over = self.over(mode.as_deref())?;
        self.symbol("[")?;
        self.keyword("eval")?;
        let Command::Eval(eval) = self.eval()? else {
            return Err(self.unexpected());
        };
        self.symbol("]")?;
        Ok(Command::Foreach(Box::new(Foreach { over, names, eval })))
    }

    /// What `mode` goes through, up to the bracket.
    fn over(&mut self, mode: Option<&str>) -> Result<Over, SqlError> {
        let start = self.at;
        let is_json = matches!(self.tokens.get(self.at), Some((Token::Name(name), _))
            if name.eq_ignore_ascii_case("json_array"))
            && matches!(self.tokens.get(self.at + 1), Some((Token::Symbol("("), _)));
        let known = mode.map(str::to_ascii_lowercase);
        match known.as_deref() {
            None if is_json => return Ok(Over::Json(self.expression()?)),
            None | Some("multifield") => {
                let mut names = Vec::new();
                while !self.peek_symbol("[") {
                    names.push(match self.text() {
                        Ok(text) => text,
                        Err(_) => self.pattern()?,
                    });
                }
                return Ok(Over::Fields(names));
            }
            Some("multivalue" | "json_array" | "auto_collections") => {}
            Some(_) => {
                let mode = mode.unwrap_or_default();
                return Err(invalid(format!("foreach mode [{mode}] is not supported")));
            }
        }
        let list = if self.peek_symbol("[") {
            None
        } else {
            Some(self.expression()?)
        };
        if list.is_some() && !self.peek_symbol("[") {
            self.at = start;
            while !self.peek_symbol("[") {
                self.expression()?;
            }
            return Err(invalid("foreach collection modes accept exactly one field"));
        }
        match (known.as_deref(), list) {
            (Some("multivalue"), Some(list)) => Ok(Over::List(list)),
            (Some("json_array"), Some(list)) => Ok(Over::Json(list)),
            (Some("auto_collections"), list) => Ok(Over::Any(list)),
            _ => Err(invalid("foreach collection modes accept exactly one field")),
        }
    }
}

#[cfg(test)]
mod tests;
