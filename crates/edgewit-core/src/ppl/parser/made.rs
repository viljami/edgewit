//! The commands that a query starts with instead of a search, and only outside of brackets (ADR 0416): `makeresults`,
//! `describe`, `rest` and `show datasources`.

use super::{Command, Parser, searches::invalid};
use crate::{
    mapping::FieldType,
    ppl::made::{self, Made},
    sql::{
        SqlError,
        lexer::Token,
        rows::{Column, timestamp},
    },
};

impl Parser {
    /// `None` for a query that starts otherwise.
    pub(super) fn made(&mut self) -> Result<Option<Command>, SqlError> {
        if self.take_keyword("makeresults") {
            return self.make().map(Some);
        }
        if self.take_keyword("graphlookup") {
            return self.graph(true).map(Some);
        }
        if self.take_keyword("describe") {
            return Ok(Some(Command::Describe(self.name()?)));
        }
        if self.take_keyword("rest") {
            return self.rest().map(Some);
        }
        if !self.take_keyword("show") {
            return Ok(None);
        }
        self.keyword("datasources")?;
        let columns = ["DATASOURCE_NAME", "CONNECTOR_TYPE"];
        Ok(Some(Command::Make(Box::new(Made {
            columns: columns
                .map(|name| Column::plain(name, FieldType::Keyword))
                .to_vec(),
            rows: Vec::new(),
        }))))
    }

    /// `[count=1] [format=csv|json] [data='a,b']`; the last of several counts.
    fn make(&mut self) -> Result<Command, SqlError> {
        let mut count = "1".to_owned();
        let (mut is_json, mut data) = (None, None);
        loop {
            if self.option("count")? {
                let Some((Token::Number(text), _)) = self.tokens.get(self.at) else {
                    return Err(self.unexpected());
                };
                count.clone_from(text);
                self.at += 1;
            } else if self.option("format")? {
                let is = self.take_keyword("json");
                if !is {
                    self.keyword("csv")?;
                }
                is_json = Some(is);
            } else if self.option("data")? {
                data = Some(self.text()?);
            } else {
                break;
            }
        }
        let now = timestamp(crate::search::now());
        let made = match (is_json, data) {
            (None, None) => made::counted(&count, &now)?,
            (Some(is_json), Some(data)) => made::read(&data, is_json, &now)?,
            _ => {
                return Err(invalid(
                    "SyntaxCheckException",
                    "makeresults format and data must be provided together",
                ));
            }
        };
        Ok(Command::Make(Box::new(made)))
    }
}

#[cfg(test)]
mod tests;
