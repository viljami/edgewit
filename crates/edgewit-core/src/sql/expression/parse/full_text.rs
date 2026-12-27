//! Reading the full-text functions: `match(field, 'words', operator='and')`, `multi_match([a, b^2], 'words')`,
//! `field = match_query('words')` and `score(match(...), 2)`.

use super::Reader;
use crate::sql::{
    expression::{
        Dialect, Expr,
        full_text::{FullText, Function, is_option, is_score},
        highlight::Highlight,
    },
    lexer::Token,
};

impl Reader<'_> {
    /// The full-text function that the call of `word`, the current token, is, or `None` for any other.
    pub(super) fn full_text(&mut self, word: &str) -> Result<Option<Expr>, usize> {
        let name = word.to_ascii_lowercase();
        if self.dialect == Dialect::Sql && name == "highlight" {
            self.at += 2;
            return self.highlight().map(Some);
        }
        if self.dialect == Dialect::Sql && is_score(&name) {
            self.at += 2;
            return self.score().map(Some);
        }
        let function = match self.dialect {
            Dialect::Sql => Function::of_sql(&name),
            Dialect::Ppl => Function::of_ppl(&name),
        };
        let Some(function) = function else {
            return Ok(None);
        };
        self.at += 2;
        let mut found = FullText {
            function,
            name,
            field: None,
            fields: Vec::new(),
            query: String::new(),
            options: Vec::new(),
            weight: None,
        };
        if function == Function::MultiMatch && self.dialect == Dialect::Sql && self.is_named() {
            self.named(&mut found)?;
            return Ok(Some(Expr::FullText(Box::new(found))));
        }
        if function.has_fields() {
            if self.take_symbol("[") {
                found.fields = self.fields()?;
                self.symbol(",")?;
            } else if self.dialect == Dialect::Sql && function != Function::MultiMatch {
                return Err(self.at);
            }
        } else if function != Function::Query {
            found.field = Some(Expr::Field(self.field()?));
            self.symbol(",")?;
        }
        found.query = self.value()?;
        found.options = self.options(is_option)?;
        Ok(Some(Expr::FullText(Box::new(found))))
    }

    /// `match_query('words')` after `field =`: the function searches `field`. `None` where something else follows.
    pub(super) fn searched(&mut self, field: &Expr) -> Result<Option<Expr>, usize> {
        let (Expr::Field(field), Some(Token::Name(word))) = (field, self.token()) else {
            return Ok(None);
        };
        let name = word.to_ascii_lowercase();
        let is_called =
            self.dialect == Dialect::Sql && matches!(self.after(1), Some(Token::Symbol("(")));
        let stands = is_called && !matches!(name.as_str(), "match" | "query");
        let Some(function) = Function::of_sql(&name).filter(|_| stands) else {
            return Ok(None);
        };
        let (mut fields, mut one) = (Vec::new(), None);
        if function.has_fields() {
            fields.push((field.clone(), None));
        } else {
            one = Some(Expr::Field(field.clone()));
        }
        self.at += 2;
        let query = self.value()?;
        self.symbol(")")?;
        Ok(Some(Expr::FullText(Box::new(FullText {
            function,
            name,
            field: one,
            fields,
            query,
            options: Vec::new(),
            weight: None,
        }))))
    }

    /// `score(function[, weight])`, after its `(`.
    fn score(&mut self) -> Result<Expr, usize> {
        let at = self.at;
        let Some(Token::Name(word)) = self.token() else {
            return Err(at);
        };
        let word = word.clone();
        if is_score(&word.to_ascii_lowercase())
            || !matches!(self.after(1), Some(Token::Symbol("(")))
        {
            return Err(at);
        }
        let Some(Expr::FullText(mut found)) = self.full_text(&word)? else {
            return Err(at);
        };
        found.weight = Some("1".to_owned());
        if self.take_symbol(",") {
            match self.token() {
                Some(Token::Number(weight)) if !weight.starts_with('-') => {
                    found.weight = Some(weight.clone());
                }
                _ => return Err(self.at),
            }
            self.at += 1;
        }
        self.symbol(")")?;
        Ok(Expr::FullText(found))
    }

    /// `highlight(field[, pre_tags='<b>'][, post_tags='</b>'])`, after its `(`.
    fn highlight(&mut self) -> Result<Expr, usize> {
        let field = self.field()?;
        let tags = self.options(Highlight::takes)?;
        Ok(Expr::Highlight(Box::new(Highlight { field, tags })))
    }

    /// Whether the arguments that start here have names: `query='words', fields='a,b'`.
    fn is_named(&self) -> bool {
        matches!(self.after(1), Some(Token::Symbol("=")))
    }

    /// `query='words', fields='a,b'` and options, in any order, up to the closing `)`.
    fn named(&mut self, found: &mut FullText) -> Result<(), usize> {
        let mut query = None;
        loop {
            let at = self.at;
            let (name, value) = self.pair()?;
            match name.as_str() {
                "query" if query.is_none() => query = Some(value),
                "fields" if found.fields.is_empty() => {
                    let names = value.split(',').map(|name| (name.trim().to_owned(), None));
                    found.fields = names.collect();
                }
                option if is_option(option) => found.options.push((name, value)),
                _ => return Err(at),
            }
            if !self.take_symbol(",") {
                break;
            }
        }
        found.query = query.ok_or(self.at)?;
        self.symbol(")")
    }

    /// `, option='value'`, any number of times, and the closing `)`.
    fn options(&mut self, is_known: fn(&str) -> bool) -> Result<Vec<(String, String)>, usize> {
        let mut options = Vec::new();
        while self.take_symbol(",") {
            let at = self.at;
            let option = self.pair()?;
            if !is_known(&option.0) {
                return Err(at);
            }
            options.push(option);
        }
        self.symbol(")")?;
        Ok(options)
    }

    /// `name='value'`, the name in lower case.
    fn pair(&mut self) -> Result<(String, String), usize> {
        let Some(Token::Name(name)) = self.token() else {
            return Err(self.at);
        };
        let name = name.to_ascii_lowercase();
        self.at += 1;
        self.symbol("=")?;
        Ok((name, self.value()?))
    }

    /// A string, a number, `true` or `false`, as text.
    fn value(&mut self) -> Result<String, usize> {
        let value = match self.token() {
            Some(Token::Text(text) | Token::Number(text)) => text.clone(),
            Some(Token::Name(word)) if ["true", "false"].contains(&word.as_str()) => word.clone(),
            _ => return Err(self.at),
        };
        self.at += 1;
        Ok(value)
    }

    /// A field's name, which may stand in quotes.
    fn field(&mut self) -> Result<String, usize> {
        let name = match self.token() {
            Some(Token::Name(name) | Token::Quoted(name) | Token::Text(name)) => name.clone(),
            Some(Token::Symbol("*")) => "*".to_owned(),
            _ => return Err(self.at),
        };
        self.at += 1;
        Ok(name)
    }

    /// `a, 'b' ^ 2, c 3.5]`: fields with their weights, after the `[`.
    fn fields(&mut self) -> Result<Vec<(String, Option<String>)>, usize> {
        let mut fields = Vec::new();
        if self.take_symbol("]") {
            return Ok(fields);
        }
        loop {
            let name = self.field()?;
            let is_weighted = self.take_symbol("^");
            let weight = match self.token() {
                Some(Token::Number(weight)) => Some(weight.clone()),
                _ if is_weighted => return Err(self.at),
                _ => None,
            };
            self.at += usize::from(weight.is_some());
            fields.push((name, weight));
            if !self.take_symbol(",") {
                break;
            }
        }
        self.symbol("]")?;
        Ok(fields)
    }
}

#[cfg(test)]
mod tests;
