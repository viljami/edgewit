//! The scripts of `bucket_script` and `moving_fn` (M11). Edgewit has no Painless: it runs the arithmetic subset that
//! dashboards send, `+ - * / %` and parentheses over numbers, `params.name`, `_value` (the one `buckets_path`
//! given as a string, which Timeline reads) and the `MovingFunctions` calls on `values`. Every number is a double, so `5 / 2` is `2.5`. Anything else is refused when the request is parsed.
//! <https://docs.opensearch.org/3.10/aggregations/pipeline/bucket-script/>

use std::collections::HashMap;

use crate::{
    error::IndexError,
    json_tree::{Kind, Node},
};

/// A parsed script.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    Number(f64),
    Param(String),
    /// `values`: the window of a `moving_fn`.
    Values,
    Neg(Box<Expr>),
    Binary(char, Box<Expr>, Box<Expr>),
    /// `MovingFunctions.name(args)`.
    Call(String, Vec<Expr>),
}

/// The `MovingFunctions` Edgewit has, with how many arguments each takes after `values`.
const FUNCTIONS: &[(&str, usize)] = &[
    ("max", 0),
    ("min", 0),
    ("sum", 0),
    ("unweightedAvg", 0),
    ("linearWeightedAvg", 0),
    ("stdDev", 1),
    ("ewma", 1),
];

/// A script's source and `params`, from a `script` value: its text, or an object with `source` (or `inline`),
/// `lang` and `params`.
///
/// # Errors
///
/// `illegal_argument_exception` for another language, a non-numeric param or a script outside the subset.
pub fn parse(agg: &str, node: &Node) -> Result<(Expr, HashMap<String, f64>), IndexError> {
    let mut params = HashMap::new();
    let source = match &node.kind {
        Kind::String(text) => text.clone(),
        Kind::Object(fields) => {
            let mut source = None;
            for field in fields {
                match (field.name.as_str(), &field.value.kind) {
                    ("source" | "inline", Kind::String(text)) => source = Some(text.clone()),
                    ("lang", Kind::String(lang)) if lang == "painless" || lang == "expression" => {}
                    ("params", Kind::Object(values)) => {
                        for value in values {
                            let Kind::Number(number) = &value.value.kind else {
                                return Err(refused(agg, "params that are not numbers"));
                            };
                            params.insert(value.name.clone(), number.as_f64().unwrap_or(f64::NAN));
                        }
                    }
                    (name, _) => return Err(refused(agg, &format!("[{name}] in a script"))),
                }
            }
            source.ok_or_else(|| refused(agg, "a script without [source]"))?
        }
        _ => return Err(refused(agg, "this script")),
    };
    let expr = Parser::new(&source)
        .script()
        .ok_or_else(|| refused(agg, &format!("the script [{source}]")))?;
    Ok((expr, params))
}

fn refused(agg: &str, what: &str) -> IndexError {
    IndexError::illegal_argument(format!(
        "{what} of [{agg}] is not supported by Edgewit: scripts may use + - * / %, numbers, params and \
         MovingFunctions on values"
    ))
}

impl Expr {
    /// The script's value with `params` and the `moving_fn` window `values`. A name not in `params` is `NaN`.
    #[must_use]
    pub fn eval(&self, params: &HashMap<String, f64>, values: &[f64]) -> f64 {
        match self {
            Self::Number(number) => *number,
            Self::Param(name) => params.get(name).copied().unwrap_or(f64::NAN),
            Self::Values => f64::NAN,
            Self::Neg(inner) => -inner.eval(params, values),
            Self::Binary(op, left, right) => {
                let (a, b) = (left.eval(params, values), right.eval(params, values));
                match op {
                    '+' => a + b,
                    '-' => a - b,
                    '*' => a * b,
                    '/' => a / b,
                    _ => a % b,
                }
            }
            Self::Call(name, args) => {
                let arg = args
                    .first()
                    .map_or(f64::NAN, |arg| arg.eval(params, values));
                super::moving::call(name, values, arg)
            }
        }
    }
}

struct Parser<'a> {
    text: &'a str,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        Self { text }
    }

    /// The whole script: an expression, optionally after `return` and before `;`.
    fn script(mut self) -> Option<Expr> {
        self.skip();
        if let Some(rest) = self.text.strip_prefix("return")
            && rest.starts_with(char::is_whitespace)
        {
            self.text = rest;
        }
        let expr = self.sum()?;
        self.eat(';');
        self.skip();
        self.text.is_empty().then_some(expr)
    }

    fn skip(&mut self) {
        self.text = self.text.trim_start();
    }

    fn eat(&mut self, c: char) -> bool {
        self.skip();
        if let Some(rest) = self.text.strip_prefix(c) {
            self.text = rest;
            true
        } else {
            false
        }
    }

    fn sum(&mut self) -> Option<Expr> {
        let mut left = self.product()?;
        loop {
            let op = if self.eat('+') {
                '+'
            } else if self.eat('-') {
                '-'
            } else {
                return Some(left);
            };
            left = Expr::Binary(op, Box::new(left), Box::new(self.product()?));
        }
    }

    fn product(&mut self) -> Option<Expr> {
        let mut left = self.unary()?;
        loop {
            let op = ['*', '/', '%'].into_iter().find(|op| self.eat(*op));
            let Some(op) = op else {
                return Some(left);
            };
            left = Expr::Binary(op, Box::new(left), Box::new(self.unary()?));
        }
    }

    fn unary(&mut self) -> Option<Expr> {
        if self.eat('-') {
            return Some(Expr::Neg(Box::new(self.unary()?)));
        }
        if self.eat('(') {
            let inner = self.sum()?;
            return self.eat(')').then_some(inner);
        }
        self.skip();
        let end = self
            .text
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '_'))
            .unwrap_or(self.text.len());
        let (word, rest) = self.text.split_at(end);
        self.text = rest;
        if let Some(name) = word.strip_prefix("params.") {
            return (!name.is_empty() && !name.contains('.')).then(|| Expr::Param(name.to_owned()));
        }
        if word == "values" {
            return Some(Expr::Values);
        }
        if word == "_value" {
            return Some(Expr::Param(word.to_owned()));
        }
        if let Some(name) = word.strip_prefix("MovingFunctions.") {
            let &(_, extra) = FUNCTIONS.iter().find(|(known, _)| *known == name)?;
            if !self.eat('(') || self.sum()? != Expr::Values {
                return None;
            }
            let mut args = Vec::new();
            for _ in 0..extra {
                if !self.eat(',') {
                    return None;
                }
                args.push(self.sum()?);
            }
            return self.eat(')').then(|| Expr::Call(name.to_owned(), args));
        }
        let number: f64 = word.trim_end_matches(['d', 'D', 'f', 'F']).parse().ok()?;
        number.is_finite().then_some(Expr::Number(number))
    }
}

#[cfg(test)]
mod tests;
