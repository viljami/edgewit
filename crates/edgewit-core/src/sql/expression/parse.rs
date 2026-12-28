//! Reading an expression: `OR`, `XOR`, `AND`, `NOT`, then comparisons and the other conditions, `+ -`, `* / %`, a
//! sign, and a literal, a field, a call or parentheses.

use serde_json::Value;

use subsearch::search;

use super::{Aggregate, Arith, Dialect, Expr, Join, signature::Function};
use crate::{
    ppl::{parser::Query, subsearch::Ask},
    sql::{
        lexer::Token,
        parser::{Op, Select, number},
    },
};

mod aggregate;
mod full_text;
mod lambda;
mod special;
mod subsearch;
mod window;

/// The functions that are no entry of a signature table.
const CHOICES: &[&str] = &[
    "if",
    "ifnull",
    "nullif",
    "coalesce",
    "isnull",
    "isnotnull",
    "typeof",
    "like",
    "regexp",
    "ilike",
];

/// The functions of PPL whose types follow from those of the values of a list.
const LISTS: &[&str] = &[
    "array",
    "mvappend",
    "mvmap",
    "transform",
    "filter",
    "exists",
    "forall",
    "reduce",
];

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
    let expr = reader.expr()?;
    *at = reader.at;
    Ok(expr)
}

/// Reads the aggregate of a `stats` of PPL from `tokens` at `at`, and moves `at` past it.
///
/// # Errors
///
/// The index of the token it cannot read.
pub fn aggregate(tokens: &[(Token, usize)], at: &mut usize) -> Result<Aggregate, usize> {
    let mut reader = Reader {
        tokens,
        at: *at,
        dialect: Dialect::Ppl,
        reserved: |_| false,
    };
    let found = reader.aggregate()?.ok_or(*at)?;
    *at = reader.at;
    Ok(found)
}

struct Reader<'a> {
    tokens: &'a [(Token, usize)],
    at: usize,
    dialect: Dialect,
    reserved: fn(&str) -> bool,
}

impl Reader<'_> {
    fn token(&self) -> Option<&Token> {
        self.after(0)
    }

    /// The token `ahead` places after the current one.
    fn after(&self, ahead: usize) -> Option<&Token> {
        self.tokens.get(self.at + ahead).map(|(token, _)| token)
    }

    fn take_symbol(&mut self, symbol: &str) -> bool {
        let found = matches!(self.token(), Some(Token::Symbol(found)) if *found == symbol);
        self.at += usize::from(found);
        found
    }

    fn symbol(&mut self, symbol: &str) -> Result<(), usize> {
        if self.take_symbol(symbol) {
            Ok(())
        } else {
            Err(self.at)
        }
    }

    fn is_word(&self, ahead: usize, word: &str) -> bool {
        matches!(self.after(ahead), Some(Token::Name(found)) if found.eq_ignore_ascii_case(word))
    }

    fn take_word(&mut self, word: &str) -> bool {
        let found = self.is_word(0, word);
        self.at += usize::from(found);
        found
    }

    fn word(&mut self, word: &str) -> Result<(), usize> {
        if self.take_word(word) {
            Ok(())
        } else {
            Err(self.at)
        }
    }

    fn expr(&mut self) -> Result<Expr, usize> {
        self.joined(Join::Or, "OR", |reader| {
            reader.joined(Join::Xor, "XOR", |reader| {
                reader.joined(Join::And, "AND", Self::not)
            })
        })
    }

    /// One or more of what `part` reads, joined by `word` from the left.
    fn joined(
        &mut self,
        join: Join,
        word: &str,
        part: impl Fn(&mut Self) -> Result<Expr, usize>,
    ) -> Result<Expr, usize> {
        let mut left = part(self)?;
        while self.take_word(word) {
            left = Expr::Join(join, Box::new(left), Box::new(part(self)?));
        }
        Ok(left)
    }

    fn not(&mut self) -> Result<Expr, usize> {
        if self.is_word(0, "NOT")
            && !matches!(self.after(1), None | Some(Token::Symbol("," | ")" | "|")))
        {
            self.at += 1;
            return Ok(Expr::Not(Box::new(self.not()?)));
        }
        self.condition()
    }

    /// A value, and what is asked of it: nothing, a comparison, `IS`, `IN`, `BETWEEN`, `LIKE` or `REGEXP`.
    fn condition(&mut self) -> Result<Expr, usize> {
        if let Some(found) = self.values_among()? {
            return Ok(found);
        }
        let mut left = self.additive()?;
        while let Some(op) = self.comparison() {
            self.at += 1;
            if op == Op::Eq
                && let Some(found) = self.searched(&left)?
            {
                left = found;
                continue;
            }
            let right = self.additive()?;
            left = Expr::Compare(op, Box::new(left), Box::new(right));
        }
        if self.is_word(0, "IS") && (self.is_word(1, "NULL") || self.is_word(1, "NOT")) {
            self.at += 1;
            let negated = self.take_word("NOT");
            self.word("NULL")?;
            return Ok(negated_if(negated, Expr::IsNull(Box::new(left))));
        }
        let negated = self.is_word(0, "NOT")
            && ["IN", "BETWEEN", "LIKE", "REGEXP"]
                .iter()
                .any(|word| self.is_word(1, word));
        self.at += usize::from(negated);
        let is_ppl = self.dialect == Dialect::Ppl;
        let left = Box::new(left);
        let asked = if self.is_word(0, "IN") && matches!(self.after(1), Some(Token::Symbol("("))) {
            self.at += 1;
            if let Some(select) = self.select()? {
                Expr::InSelect(left, select)
            } else {
                self.at += 1;
                Expr::In(left, self.arguments()?)
            }
        } else if let Some(query) = self.search_after("IN") {
            search(Ask::In(vec![*left]), query)
        } else if self.take_word("BETWEEN") {
            let low = self.additive()?;
            self.word("AND")?;
            Expr::Between(left, Box::new(low), Box::new(self.additive()?))
        } else if self.take_word("LIKE") || (is_ppl && !negated && self.take_word("ILIKE")) {
            Expr::Like(left, Box::new(self.additive()?))
        } else if self.is_word(0, "REGEXP") && matches!(self.after(1), Some(Token::Text(_))) {
            self.at += 1;
            Expr::Regexp(left, Box::new(self.additive()?))
        } else if negated {
            return Err(self.at);
        } else {
            return Ok(*left);
        };
        Ok(negated_if(negated, asked))
    }

    fn comparison(&self) -> Option<Op> {
        Some(match self.token() {
            Some(Token::Symbol("=")) => Op::Eq,
            Some(Token::Symbol("==")) if self.dialect == Dialect::Ppl => Op::Eq,
            Some(Token::Symbol("!=" | "<>")) => Op::Ne,
            Some(Token::Symbol("<")) => Op::Lt,
            Some(Token::Symbol("<=")) => Op::Le,
            Some(Token::Symbol(">")) => Op::Gt,
            Some(Token::Symbol(">=")) => Op::Ge,
            _ => return None,
        })
    }

    fn additive(&mut self) -> Result<Expr, usize> {
        let mut left = self.term()?;
        loop {
            let op = match self.token() {
                Some(Token::Symbol("+")) => Arith::Add,
                Some(Token::Symbol("-")) => Arith::Sub,
                // `n -1` reads as `n` and the number `-1`: a subtraction, of all that is multiplied with it.
                Some(Token::Number(text)) if text.starts_with('-') => {
                    let first = number(&text[1..]).ok_or(self.at)?;
                    self.at += 1;
                    let right = self.multiplied(Expr::Literal(first))?;
                    left = Expr::Arith(Arith::Sub, Box::new(left), Box::new(right));
                    continue;
                }
                _ => return Ok(left),
            };
            self.at += 1;
            left = Expr::Arith(op, Box::new(left), Box::new(self.term()?));
        }
    }

    fn term(&mut self) -> Result<Expr, usize> {
        let first = self.unary()?;
        self.multiplied(first)
    }

    /// `left`, and what it is multiplied with or divided by.
    fn multiplied(&mut self, mut left: Expr) -> Result<Expr, usize> {
        loop {
            let op = match self.token() {
                Some(Token::Symbol("*")) => Arith::Mul,
                Some(Token::Symbol("/")) => Arith::Div,
                Some(Token::Symbol("%")) => Arith::Rem,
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
                if let Some(select) = self.select()? {
                    return Ok(Expr::Select(select));
                }
                self.at += 1;
                let inner = self.expr()?;
                self.symbol(")")?;
                return Ok(inner);
            }
            Token::Number(text) => Expr::Literal(number(text).ok_or(at)?),
            Token::Text(text) => Expr::Literal(Value::String(text.clone())),
            Token::Quoted(name) => Expr::Field(name.clone()),
            Token::Name(word) => {
                let word = word.clone();
                if self.is_word(0, "EXISTS") && matches!(self.after(2), Some(Token::Select(_))) {
                    self.at += 1;
                    let select = self.select()?.ok_or(self.at)?;
                    return Ok(Expr::Exists(select));
                }
                if let Some(query) = self.search_after("EXISTS") {
                    return Ok(search(Ask::Exists, query));
                }
                if let Some(special) = self.special(&word)? {
                    return Ok(special);
                }
                if matches!(self.after(1), Some(Token::Symbol("("))) && !(self.reserved)(&word) {
                    if self.dialect == Dialect::Sql {
                        if let Some(ranking) = self.ranking(&word)? {
                            return Ok(ranking);
                        }
                        if let Some(aggregate) = self.aggregate()? {
                            return self.of_rows(aggregate);
                        }
                    }
                    if let Some(found) = self.full_text(&word)? {
                        return Ok(found);
                    }
                    return self.call(&word);
                }
                if (self.reserved)(&word) {
                    return Err(at);
                }
                Expr::Field(word)
            }
            Token::Search(query) => search(Ask::Value, Query::clone(query)),
            Token::Symbol(_) | Token::Select(_) => return Err(at),
        };
        self.at += 1;
        Ok(expr)
    }

    /// The `SELECT` in the parentheses that start here, `None` for other parentheses.
    fn select(&mut self) -> Result<Option<Box<Select>>, usize> {
        let (Some(Token::Symbol("(")), Some(Token::Select(select))) =
            (self.after(0), self.after(1))
        else {
            return Ok(None);
        };
        let select = select.clone();
        self.at += 2;
        self.symbol(")")?;
        Ok(Some(select))
    }

    /// A call of the function `word`, which `(` follows.
    fn call(&mut self, word: &str) -> Result<Expr, usize> {
        let name = word.to_ascii_lowercase();
        let is_ppl = self.dialect == Dialect::Ppl;
        let known = CHOICES.contains(&name.as_str())
            || Function::named(&name, self.dialect).is_some()
            || (is_ppl && LISTS.contains(&name.as_str()));
        if is_ppl && !known {
            return Err(self.at + 1);
        }
        self.at += 2;
        if is_ppl && name == "mvmap" {
            return self.mvmap(name);
        }
        let mut args = if is_ppl && LISTS.contains(&name.as_str()) {
            self.with_lambdas()?
        } else {
            self.arguments()?
        };
        // `like(a, 'p%')` is `a LIKE 'p%'`.
        if matches!(name.as_str(), "like" | "ilike" | "regexp")
            && args.len() == 2
            && let (Some(pattern), Some(value)) = (args.pop(), args.pop())
        {
            let (value, pattern) = (Box::new(value), Box::new(pattern));
            return Ok(if name == "regexp" {
                Expr::Regexp(value, pattern)
            } else {
                Expr::Like(value, pattern)
            });
        }
        Ok(Expr::Call(name, args))
    }

    /// Expressions up to the closing `)`, separated by commas.
    fn arguments(&mut self) -> Result<Vec<Expr>, usize> {
        let mut args = Vec::new();
        if self.take_symbol(")") {
            return Ok(args);
        }
        args.push(self.expr()?);
        while self.take_symbol(",") {
            args.push(self.expr()?);
        }
        self.symbol(")")?;
        Ok(args)
    }
}

fn negated_if(negated: bool, expr: Expr) -> Expr {
    if negated {
        Expr::Not(Box::new(expr))
    } else {
        expr
    }
}
