//! Expressions (ADR 0050): the computed columns of SQL and the values of PPL's `eval`. Fields, literals, `-x`,
//! `+ - * / %`, comparisons and the functions in [`FUNCTIONS`], with the types and values OpenSearch's SQL plugin
//! gives them.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/functions/>

use serde_json::Value;

use super::{lexer::Token, parser::Op};

mod eval;
mod kind;

pub use eval::evaluate;
pub use kind::kind;

/// The language an expression is written in: their types and errors differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Sql,
    Ppl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arith {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

impl Arith {
    /// The operator as written.
    #[must_use]
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::Div => "/",
            Self::Rem => "%",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expr {
    Field(String),
    Literal(Value),
    Negate(Box<Expr>),
    Arith(Arith, Box<Expr>, Box<Expr>),
    Compare(Op, Box<Expr>, Box<Expr>),
    /// A function by its lowercase name, and its arguments.
    Call(String, Vec<Expr>),
}

/// The functions expressions call.
pub const FUNCTIONS: &[&str] = &[
    "abs",
    "ceil",
    "ceiling",
    "concat",
    "floor",
    "if",
    "ifnull",
    "isnotnull",
    "isnull",
    "length",
    "lower",
    "ltrim",
    "mod",
    "pow",
    "power",
    "round",
    "rtrim",
    "sqrt",
    "substr",
    "substring",
    "trim",
    "upper",
];

impl Expr {
    /// Adds the fields the expression reads to `names`.
    pub fn fields(&self, names: &mut Vec<String>) {
        match self {
            Self::Field(name) => names.push(name.clone()),
            Self::Literal(_) => {}
            Self::Negate(inner) => inner.fields(names),
            Self::Arith(_, left, right) | Self::Compare(_, left, right) => {
                left.fields(names);
                right.fields(names);
            }
            Self::Call(_, args) => args.iter().for_each(|arg| arg.fields(names)),
        }
    }
}

/// Reads an expression from `tokens` at `at`, and moves `at` past it. Names `reserved` says are keywords end it.
///
/// # Errors
///
/// The index of the token it cannot read (the number of tokens at the end): in PPL, the `(` after an unknown
/// function's name.
pub fn parse(
    tokens: &[(Token, usize)],
    at: &mut usize,
    dialect: Dialect,
    reserved: fn(&str) -> bool,
) -> Result<Expr, usize> {
    let mut reader = Reader {
        tokens,
        at: *at,
        dialect,
        reserved,
    };
    let expr = reader.comparison()?;
    *at = reader.at;
    Ok(expr)
}

struct Reader<'a> {
    tokens: &'a [(Token, usize)],
    at: usize,
    dialect: Dialect,
    reserved: fn(&str) -> bool,
}

impl Reader<'_> {
    fn token(&self) -> Option<&Token> {
        self.tokens.get(self.at).map(|(token, _)| token)
    }

    fn take_symbol(&mut self, symbol: &str) -> bool {
        let found = matches!(self.token(), Some(Token::Symbol(found)) if *found == symbol);
        if found {
            self.at += 1;
        }
        found
    }

    fn comparison(&mut self) -> Result<Expr, usize> {
        let left = self.additive()?;
        let op = match self.token() {
            Some(Token::Symbol("=")) => Op::Eq,
            Some(Token::Symbol("==")) if self.dialect == Dialect::Ppl => Op::Eq,
            Some(Token::Symbol("!=" | "<>")) => Op::Ne,
            Some(Token::Symbol("<")) => Op::Lt,
            Some(Token::Symbol("<=")) => Op::Le,
            Some(Token::Symbol(">")) => Op::Gt,
            Some(Token::Symbol(">=")) => Op::Ge,
            _ => return Ok(left),
        };
        self.at += 1;
        let right = self.additive()?;
        Ok(Expr::Compare(op, Box::new(left), Box::new(right)))
    }

    fn additive(&mut self) -> Result<Expr, usize> {
        let mut left = self.term()?;
        loop {
            let op = match self.token() {
                Some(Token::Symbol("+")) => Arith::Add,
                Some(Token::Symbol("-")) => Arith::Sub,
                // `n -1` reads as `n` and the number `-1`: a subtraction.
                Some(Token::Number(text)) if text.starts_with('-') => {
                    let number = super::parser::number(&text[1..]).ok_or(self.at)?;
                    self.at += 1;
                    left = Expr::Arith(Arith::Sub, Box::new(left), Box::new(Expr::Literal(number)));
                    continue;
                }
                _ => return Ok(left),
            };
            self.at += 1;
            left = Expr::Arith(op, Box::new(left), Box::new(self.term()?));
        }
    }

    fn term(&mut self) -> Result<Expr, usize> {
        let mut left = self.unary()?;
        loop {
            let op = match self.token() {
                Some(Token::Symbol("*")) => Arith::Mul,
                Some(Token::Symbol("/")) => Arith::Div,
                Some(Token::Name(word)) if word == "%" => Arith::Rem,
                _ => return Ok(left),
            };
            self.at += 1;
            left = Expr::Arith(op, Box::new(left), Box::new(self.unary()?));
        }
    }

    fn unary(&mut self) -> Result<Expr, usize> {
        if self.take_symbol("-") {
            return Ok(Expr::Negate(Box::new(self.unary()?)));
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<Expr, usize> {
        let at = self.at;
        let expr = match self.token().ok_or(at)? {
            Token::Symbol("(") => {
                self.at += 1;
                let inner = self.comparison()?;
                if !self.take_symbol(")") {
                    return Err(self.at);
                }
                return Ok(inner);
            }
            Token::Number(text) => Expr::Literal(super::parser::number(text).ok_or(at)?),
            Token::Text(text) => Expr::Literal(Value::String(text.clone())),
            Token::Quoted(name) => Expr::Field(name.clone()),
            Token::Name(word) if word.eq_ignore_ascii_case("true") => Expr::Literal(true.into()),
            Token::Name(word) if word.eq_ignore_ascii_case("false") => Expr::Literal(false.into()),
            Token::Name(word)
                if matches!(self.tokens.get(at + 1), Some((Token::Symbol("("), _))) =>
            {
                let name = word.to_ascii_lowercase();
                if self.dialect == Dialect::Ppl && !FUNCTIONS.contains(&name.as_str()) {
                    return Err(at + 1);
                }
                self.at += 2;
                return self.call(name);
            }
            Token::Name(word) if !(self.reserved)(word) && word != "%" => Expr::Field(word.clone()),
            _ => return Err(at),
        };
        self.at += 1;
        Ok(expr)
    }

    /// The arguments of the function `name`, after its `(`.
    fn call(&mut self, name: String) -> Result<Expr, usize> {
        let mut args = Vec::new();
        if !self.take_symbol(")") {
            args.push(self.comparison()?);
            while self.take_symbol(",") {
                args.push(self.comparison()?);
            }
            if !self.take_symbol(")") {
                return Err(self.at);
            }
        }
        Ok(Expr::Call(name, args))
    }
}

#[cfg(test)]
mod tests;
