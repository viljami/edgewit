//! What statements compute: operators by how tight they bind, then the calls and fields behind a value.

use super::{
    Parser,
    operators::{ELVIS, INSTANCE, assigning, between},
};
use crate::{
    ast::{Block, Expr, Kind, Lambda, Op, Statement, Step},
    fault::Fault,
    lexer::Token,
};

impl Parser<'_> {
    pub(super) fn expression(&mut self) -> Result<Expr, Fault> {
        self.deeper(Self::whole)
    }

    fn whole(&mut self) -> Result<Expr, Fault> {
        let at = self.place();
        let first = self.joined(0)?;
        if self.take("?") {
            let then = self.expression()?;
            self.expect(":")?;
            let other = self.expression()?;
            let kind = Kind::Choice(Box::new(first), Box::new(then), Box::new(other));
            return self.expr(at, kind);
        }
        let op = match self.token(0) {
            Some(Token::Sign(sign)) => assigning(sign),
            _ => None,
        };
        let at = first.at;
        if op.is_none() && !self.is_next("=") {
            return Ok(first);
        }
        self.at += 1;
        let value = Box::new(self.expression()?);
        let kind = Kind::Assign {
            to: Box::new(first),
            op,
            value,
            is_before: false,
        };
        self.expr(at, kind)
    }

    /// Values joined by operators that bind at least as tight as `least`.
    fn joined(&mut self, least: u8) -> Result<Expr, Fault> {
        let at = self.place();
        let mut left = self.unary()?;
        while let Some(Token::Sign(sign)) = self.token(0) {
            let sign = *sign;
            let kind = if sign == "instanceof" && INSTANCE >= least {
                self.at += 1;
                let class = self.class().ok_or_else(|| self.unexpected())?;
                Kind::InstanceOf(Box::new(left), class)
            } else if sign == "?:" && ELVIS >= least {
                self.at += 1;
                let right = self.deeper(|parser| parser.joined(ELVIS))?;
                Kind::Elvis(Box::new(left), Box::new(right))
            } else if let Some((op, tight)) = between(sign).filter(|(_, tight)| *tight >= least) {
                self.at += 1;
                let right = self.joined(tight + 1)?;
                Kind::Binary(op, Box::new(left), Box::new(right))
            } else {
                break;
            };
            left = self.expr(at, kind)?;
        }
        Ok(left)
    }

    fn unary(&mut self) -> Result<Expr, Fault> {
        let at = self.place();
        let Some(Token::Sign(sign)) = self.token(0) else {
            return self.chain();
        };
        let op = match *sign {
            "!" => Op::Not,
            "~" => Op::BitNot,
            "+" => Op::Add,
            "-" => Op::Sub,
            "++" | "--" => {
                let op = if *sign == "++" { Op::Add } else { Op::Sub };
                self.at += 1;
                let to = self.primary_chain()?;
                return self.step(at, to, op, false);
            }
            "(" => {
                if let Some(cast) = self.cast()? {
                    return Ok(cast);
                }
                return self.chain();
            }
            _ => return self.chain(),
        };
        self.at += 1;
        let value = self.deeper(Self::unary)?;
        self.expr(at, Kind::Unary(op, Box::new(value)))
    }

    /// `to++` and `--to`.
    fn step(&mut self, at: usize, to: Expr, op: Op, is_before: bool) -> Result<Expr, Fault> {
        let one = Kind::Number {
            text: "1".to_owned(),
            radix: 10,
        };
        let kind = Kind::Assign {
            to: Box::new(to),
            op: Some(op),
            value: Box::new(self.expr(at, one)?),
            is_before,
        };
        self.expr(at, kind)
    }

    /// `(int) value` and `(List) value`, if that is what a bracket starts.
    fn cast(&mut self) -> Result<Option<Expr>, Fault> {
        let (start, at) = (self.at, self.place());
        self.at += 1;
        let is_plain = matches!(
            self.token(0),
            Some(Token::Primitive(_) | Token::Sign("def"))
        );
        let class = self.class();
        if let Some(class) = class
            && self.take(")")
            && (is_plain && !class.ends_with(']') || self.is_value())
        {
            let value = self.deeper(Self::unary)?;
            return self.expr(at, Kind::Cast(class, Box::new(value))).map(Some);
        }
        self.at = start;
        Ok(None)
    }

    /// Whether a value starts here that a cast can stand before: no sign, which would be a calculation.
    fn is_value(&self) -> bool {
        match self.token(0) {
            Some(Token::Sign(sign)) => {
                ["(", "!", "~", "new", "true", "false", "null"].contains(sign)
            }
            Some(_) => true,
            None => false,
        }
    }

    fn chain(&mut self) -> Result<Expr, Fault> {
        let at = self.place();
        let chain = self.primary_chain()?;
        for (sign, op) in [("++", Op::Add), ("--", Op::Sub)] {
            if self.take(sign) {
                return self.step(at, chain, op, true);
            }
        }
        Ok(chain)
    }

    /// A value and the calls, fields and items after it.
    fn primary_chain(&mut self) -> Result<Expr, Fault> {
        let mut value = self.primary()?;
        loop {
            let at = self.place();
            let kind = if self.is_next(".") || self.is_next("?.") {
                self.member(value)?
            } else if self.is_next("[") {
                self.at += 1;
                let index = Box::new(self.expression()?);
                self.expect("]")?;
                let of = Box::new(value);
                Kind::Item { of, index }
            } else {
                return Ok(value);
            };
            value = self.expr(at, kind)?;
        }
    }

    /// `.name`, `.name(…)` and `.0` of `of`.
    fn member(&mut self, of: Expr) -> Result<Kind, Fault> {
        let is_safe = self.is_next("?.");
        self.at += 1;
        let of = Box::new(of);
        let name = match self.token(0) {
            Some(Token::Member(name)) => name.clone(),
            Some(Token::Index(index)) => {
                let name = index.clone();
                self.at += 1;
                return Ok(Kind::Field { of, name, is_safe });
            }
            _ => return Err(self.unexpected()),
        };
        self.at += 1;
        if !self.is_next("(") {
            return Ok(Kind::Field { of, name, is_safe });
        }
        let given = self.given()?;
        Ok(Kind::Call {
            of,
            name,
            given,
            is_safe,
        })
    }

    /// `(a, x -> x + 1, String::length)`.
    fn given(&mut self) -> Result<Vec<Expr>, Fault> {
        self.expect("(")?;
        let mut given = Vec::new();
        while !self.take(")") {
            if !given.is_empty() {
                self.expect(",")?;
            }
            given.push(self.argument()?);
        }
        Ok(given)
    }

    fn argument(&mut self) -> Result<Expr, Fault> {
        if let Some(lambda) = self.deeper(Self::lambda)? {
            return Ok(lambda);
        }
        let (start, at) = (self.at, self.place());
        let of = if self.take("this") {
            Some("this".to_owned())
        } else {
            self.class()
        };
        if let Some(of) = of
            && self.take("::")
        {
            let name = if self.take("new") {
                "new".to_owned()
            } else {
                self.name()?
            };
            return self.expr(at, Kind::Reference { of, name });
        }
        self.at = start;
        self.expression()
    }

    /// `x -> x + 1`, `(a, int b) -> { … }`.
    fn lambda(&mut self) -> Result<Option<Expr>, Fault> {
        let (start, at) = (self.at, self.place());
        let Some(takes) = self.lambda_parameters() else {
            self.at = start;
            return Ok(None);
        };
        let from = self.place();
        let around = std::mem::take(&mut self.tallest);
        let body = if self.is_next("{") {
            let body = self.block()?;
            body.unwrap_or(Block {
                at: from,
                statements: Vec::new(),
            })
        } else {
            let value = self.expression()?;
            let kind = Step::Return(Some(value));
            let statements = vec![Statement { at, kind }];
            Block { at, statements }
        };
        let height = self.tallest;
        self.tallest = around.max(height);
        let lambda = Lambda {
            height,
            takes,
            body,
        };
        self.expr(at, Kind::Lambda(lambda)).map(Some)
    }

    /// The parameters of a lambda with their `->`, or nothing for something else.
    fn lambda_parameters(&mut self) -> Option<Vec<(Option<String>, String)>> {
        let mut takes = Vec::new();
        if self.take("(") {
            while !self.take(")") {
                if !takes.is_empty() && !self.take(",") {
                    return None;
                }
                let class = self.class_before_name();
                takes.push((class, self.name().ok()?));
            }
        } else {
            takes.push((None, self.name().ok()?));
        }
        self.take("->").then_some(takes)
    }

    fn primary(&mut self) -> Result<Expr, Fault> {
        let at = self.place();
        let Some(token) = self.token(0).cloned() else {
            return Err(self.unexpected());
        };
        let number = |text, radix| Kind::Number { text, radix };
        let kind = match token {
            Token::Integer(text) => number(text, 10),
            Token::Hex(text) => number(text, 16),
            Token::Octal(text) => number(text, 8),
            Token::Decimal(text) => Kind::Decimal(text),
            Token::Text(text) => Kind::Text(text),
            Token::Regex { pattern, flags } => Kind::Regex { pattern, flags },
            Token::Name(name) if self.is_ahead(1, "(") => {
                self.at += 1;
                let given = self.given()?;
                return self.expr(at, Kind::Own { name, given });
            }
            Token::Name(name) => Kind::Symbol(name),
            Token::Sign("true") => Kind::Bool(true),
            Token::Sign("false") => Kind::Bool(false),
            Token::Sign("null") => Kind::Null,
            Token::Sign("new") => return self.made(),
            Token::Sign("[") => return self.collection(),
            Token::Sign("(") => {
                self.at += 1;
                let value = self.expression()?;
                self.expect(")")?;
                return Ok(value);
            }
            _ => return Err(self.unexpected()),
        };
        self.at += 1;
        self.expr(at, kind)
    }

    /// `new ArrayList()`, `new int[3]` and `new int[] {1, 2}`.
    fn made(&mut self) -> Result<Expr, Fault> {
        let at = self.place();
        self.at += 1;
        let class = self.plain_class().ok_or_else(|| self.unexpected())?;
        if self.is_next("(") {
            let given = self.given()?;
            return self.expr(at, Kind::New { class, given });
        }
        let (mut class, mut given) = (class, Vec::new());
        let is_filled = self.is_next("[") && self.is_ahead(1, "]");
        if is_filled {
            self.at += 2;
            class.push_str("[]");
            self.expect("{")?;
            while !self.take("}") {
                if !given.is_empty() {
                    self.expect(",")?;
                }
                given.push(self.expression()?);
            }
        } else {
            while self.take("[") {
                given.push(self.expression()?);
                self.expect("]")?;
                class.push_str("[]");
            }
            if given.is_empty() {
                return Err(self.unexpected());
            }
        }
        let kind = Kind::Array {
            class,
            given,
            is_filled,
        };
        self.expr(at, kind)
    }

    /// `[1, 2]`, `[:]` and `['a': 1]`.
    fn collection(&mut self) -> Result<Expr, Fault> {
        let at = self.place();
        self.at += 1;
        if self.is_next(":") && self.is_ahead(1, "]") {
            self.at += 2;
            return self.expr(at, Kind::Map(Vec::new()));
        }
        let (mut items, mut pairs) = (Vec::new(), Vec::new());
        while !self.take("]") {
            let is_first = items.is_empty() && pairs.is_empty();
            if !is_first {
                self.expect(",")?;
            }
            let item = self.expression()?;
            if (is_first || !pairs.is_empty()) && self.is_next(":") {
                self.at += 1;
                pairs.push((item, self.expression()?));
            } else if pairs.is_empty() {
                items.push(item);
            } else {
                return Err(self.unexpected());
            }
        }
        let kind = if pairs.is_empty() {
            Kind::List(items)
        } else {
            Kind::Map(pairs)
        };
        self.expr(at, kind)
    }
}
