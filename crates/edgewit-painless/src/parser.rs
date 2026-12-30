//! Reads the statements of a script; [`expression`] reads what they compute.

use crate::{
    ast::{Block, Expr, Function, Kind, Script, Statement, Step},
    fault::{Fault, compile, plain},
    lexer::{Placed, Token, tokens},
};

mod expression;
mod operators;

/// How deep brackets and blocks may lie in each other. Java ends such a script with a stack overflow, later.
const DEEPEST: usize = 100;
/// How many calculations and calls may follow each other in one expression, such as `a + b + c`.
const TALLEST: usize = 250;

/// Reads `script`.
///
/// # Errors
///
/// The first place that is no Painless.
pub fn parse(script: &str) -> Result<Script, Fault> {
    let mut parser = Parser {
        tokens: tokens(script)?,
        at: 0,
        end: script.len(),
        script,
        depth: 0,
        tallest: 0,
    };
    let mut functions = Vec::new();
    while let Some(function) = parser.function()? {
        functions.push(function);
    }
    let at = parser.place();
    let mut statements = Vec::new();
    while !parser.is_done() {
        statements.push(parser.statement(false)?);
    }
    Ok(Script {
        functions,
        body: Block { at, statements },
    })
}

struct Parser<'a> {
    tokens: Vec<Placed>,
    at: usize,
    end: usize,
    script: &'a str,
    depth: usize,
    /// The greatest height of the expressions so far; in a lambda, of those in it.
    tallest: usize,
}

fn too_deep(at: usize) -> Fault {
    Fault {
        at: Some(at),
        ..plain("StackOverflowError")
    }
}

impl Parser<'_> {
    fn is_done(&self) -> bool {
        self.at >= self.tokens.len()
    }

    fn token(&self, ahead: usize) -> Option<&Token> {
        self.tokens.get(self.at + ahead).map(|next| &next.token)
    }

    /// Where the next token starts.
    fn place(&self) -> usize {
        self.tokens.get(self.at).map_or(self.end, |next| next.from)
    }

    fn is_next(&self, sign: &str) -> bool {
        self.is_ahead(0, sign)
    }

    fn is_ahead(&self, ahead: usize, sign: &str) -> bool {
        matches!(self.token(ahead), Some(Token::Sign(next)) if *next == sign)
    }

    fn take(&mut self, sign: &str) -> bool {
        let is_next = self.is_next(sign);
        self.at += usize::from(is_next);
        is_next
    }

    fn expect(&mut self, sign: &str) -> Result<(), Fault> {
        if self.take(sign) {
            Ok(())
        } else {
            Err(self.unexpected())
        }
    }

    /// The refusal of the next token.
    fn unexpected(&self) -> Fault {
        match self.tokens.get(self.at) {
            Some(next) => {
                let text = &self.script[next.from..next.to];
                let why = format!("invalid sequence of tokens near ['{text}'].");
                compile(next.from, why)
            }
            None => compile(self.end, "unexpected end of script."),
        }
    }

    /// The refusal of what stands where a statement could end.
    fn unended(&self) -> Fault {
        let mut fault = self.unexpected();
        if let Some(next) = self.tokens.get(self.at) {
            let text = &self.script[next.from..next.to];
            fault.why = Some(format!(
                "unexpected token ['{text}'] was expecting one of [{{<EOF>, ';'}}]."
            ));
        }
        fault
    }

    /// `read` one level deeper.
    fn deeper<T>(&mut self, read: impl FnOnce(&mut Self) -> Result<T, Fault>) -> Result<T, Fault> {
        if self.depth >= DEEPEST {
            return Err(too_deep(self.place()));
        }
        self.depth += 1;
        let result = read(self);
        self.depth -= 1;
        result
    }

    fn name(&mut self) -> Result<String, Fault> {
        let Some(Token::Name(name)) = self.token(0) else {
            return Err(self.unexpected());
        };
        let name = name.clone();
        self.at += 1;
        Ok(name)
    }

    /// `int`, `def` or `java.util.List`, without brackets.
    fn plain_class(&mut self) -> Option<String> {
        let mut class = match self.token(0) {
            Some(Token::Primitive(name)) => (*name).to_owned(),
            Some(Token::Sign("def")) => "def".to_owned(),
            Some(Token::Name(name)) => name.clone(),
            _ => return None,
        };
        let has_parts = matches!(self.token(0), Some(Token::Name(_)));
        self.at += 1;
        while has_parts && self.is_next(".") {
            let Some(Token::Member(part)) = self.token(1) else {
                break;
            };
            class.push('.');
            class.push_str(part);
            self.at += 2;
        }
        Some(class)
    }

    /// A type with its `[]`.
    fn class(&mut self) -> Option<String> {
        let mut class = self.plain_class()?;
        while self.is_next("[") && self.is_ahead(1, "]") {
            class.push_str("[]");
            self.at += 2;
        }
        Some(class)
    }

    /// The type that a name follows, or nothing, without going on.
    fn class_before_name(&mut self) -> Option<String> {
        let start = self.at;
        let class = self.class();
        if class.is_some() && matches!(self.token(0), Some(Token::Name(_))) {
            return class;
        }
        self.at = start;
        None
    }

    fn function(&mut self) -> Result<Option<Function>, Fault> {
        let (start, at) = (self.at, self.place());
        let Some(gives) = self.class_before_name() else {
            return Ok(None);
        };
        let name = self.name()?;
        if !self.take("(") {
            self.at = start;
            return Ok(None);
        }
        let mut takes = Vec::new();
        while !self.take(")") {
            if !takes.is_empty() {
                self.expect(",")?;
            }
            let class = self.class().ok_or_else(|| self.unexpected())?;
            takes.push((class, self.name()?));
        }
        let body = self.block()?;
        Ok(Some(Function {
            at,
            gives,
            name,
            takes,
            body,
        }))
    }

    /// Statements in braces; nothing when there are none.
    fn block(&mut self) -> Result<Option<Block>, Fault> {
        let at = self.place();
        self.expect("{")?;
        let mut statements = Vec::new();
        while !self.take("}") {
            if self.is_done() {
                return Err(self.unexpected());
            }
            statements.push(self.statement(true)?);
        }
        Ok((!statements.is_empty()).then_some(Block { at, statements }))
    }

    /// A block, or a statement alone.
    fn trailer(&mut self) -> Result<Option<Block>, Fault> {
        if self.is_next("{") {
            return self.deeper(Self::block);
        }
        let at = self.place();
        let statements = vec![self.deeper(|parser| parser.statement(false))?];
        Ok(Some(Block { at, statements }))
    }

    /// What a loop does: `;` is nothing.
    fn looped(&mut self) -> Result<Option<Block>, Fault> {
        if self.take(";") {
            return Ok(None);
        }
        self.trailer()
    }

    /// A statement, which may stand before the `}` of its block without a `;`.
    fn statement(&mut self, is_in_block: bool) -> Result<Statement, Fault> {
        let at = self.place();
        let word = match self.token(0) {
            Some(Token::Sign(word)) => *word,
            _ => "",
        };
        let kind = match word {
            "if" => self.choice()?,
            "while" => {
                self.at += 1;
                let when = self.bracketed()?;
                Step::While(when, self.looped()?)
            }
            "for" => self.repeated()?,
            "try" => self.tried()?,
            _ => {
                let kind = self.delimited(word)?;
                let is_last = self.is_done() || is_in_block && self.is_next("}");
                if !is_last && !self.take(";") {
                    return Err(self.unended());
                }
                kind
            }
        };
        Ok(Statement { at, kind })
    }

    /// A statement that ends with a `;`.
    fn delimited(&mut self, word: &str) -> Result<Step, Fault> {
        let has_word = ["do", "continue", "break", "return", "throw"].contains(&word);
        self.at += usize::from(has_word);
        Ok(match word {
            "do" => {
                let body = self.deeper(Self::block)?;
                self.expect("while")?;
                Step::Do(body, self.bracketed()?)
            }
            "continue" => Step::Continue,
            "break" => Step::Break,
            "return" => {
                let is_alone = self.is_done() || self.is_next(";") || self.is_next("}");
                Step::Return((!is_alone).then(|| self.expression()).transpose()?)
            }
            "throw" => Step::Throw(self.expression()?),
            _ => self.declaration_or_expression()?,
        })
    }

    fn declaration_or_expression(&mut self) -> Result<Step, Fault> {
        let Some(class) = self.class_before_name() else {
            return Ok(Step::Expression(self.expression()?));
        };
        let mut names = Vec::new();
        loop {
            let at = self.place();
            let name = self.name()?;
            let value = self.take("=").then(|| self.expression()).transpose()?;
            names.push((at, name, value));
            if !self.take(",") {
                return Ok(Step::Declare { class, names });
            }
        }
    }

    fn bracketed(&mut self) -> Result<Expr, Fault> {
        self.expect("(")?;
        let value = self.expression()?;
        self.expect(")")?;
        Ok(value)
    }

    fn choice(&mut self) -> Result<Step, Fault> {
        self.at += 1;
        let when = self.bracketed()?;
        let then = self.trailer()?;
        let other = self.take("else").then(|| self.trailer()).transpose()?;
        Ok(Step::If { when, then, other })
    }

    fn repeated(&mut self) -> Result<Step, Fault> {
        self.at += 1;
        self.expect("(")?;
        if let Some(each) = self.each()? {
            return Ok(each);
        }
        let at = self.place();
        let first = if self.is_next(";") {
            None
        } else {
            let kind = self.declaration_or_expression()?;
            Some(Box::new(Statement { at, kind }))
        };
        self.expect(";")?;
        let when = (!self.is_next(";")).then(|| self.expression());
        let when = when.transpose()?;
        self.expect(";")?;
        let after = (!self.is_next(")")).then(|| self.expression());
        let after = after.transpose()?;
        self.expect(")")?;
        let body = self.looped()?;
        Ok(Step::For {
            first,
            when,
            after,
            body,
        })
    }

    /// `for (def item : items)` and `for (item in items)`, after their bracket.
    fn each(&mut self) -> Result<Option<Step>, Fault> {
        let start = self.at;
        let class = if self.is_ahead(1, "in") {
            Some("def".to_owned())
        } else {
            self.class_before_name()
        };
        let (Some(class), Some(Token::Name(name))) = (class, self.token(0)) else {
            self.at = start;
            return Ok(None);
        };
        let name = name.clone();
        self.at += 1;
        if !self.take(":") && !self.take("in") {
            self.at = start;
            return Ok(None);
        }
        let of = self.expression()?;
        self.expect(")")?;
        let body = self.trailer()?;
        Ok(Some(Step::Each {
            class,
            name,
            of,
            body,
        }))
    }

    fn tried(&mut self) -> Result<Step, Fault> {
        self.at += 1;
        let body = self.deeper(Self::block)?;
        let mut catches = Vec::new();
        while self.is_next("catch") || catches.is_empty() {
            let at = self.place();
            self.expect("catch")?;
            self.expect("(")?;
            let class = self.plain_class().ok_or_else(|| self.unexpected())?;
            let name = self.name()?;
            self.expect(")")?;
            catches.push((at, class, name, self.deeper(Self::block)?));
        }
        Ok(Step::Try { body, catches })
    }

    /// A new expression of `kind`.
    fn expr(&mut self, at: usize, kind: Kind) -> Result<Expr, Fault> {
        let expr = Expr::new(at, kind);
        if expr.height > TALLEST {
            return Err(too_deep(at));
        }
        self.tallest = self.tallest.max(expr.height);
        Ok(expr)
    }
}
