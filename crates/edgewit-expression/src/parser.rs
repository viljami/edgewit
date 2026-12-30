//! Reads an expression, with the precedence of its operators in JavaScript.

use crate::{
    lexer::{self, Kind, Token},
    unread::{Cause, Unread, quoted},
};

/// So deep expressions may stand in one another.
pub const DEEPEST: usize = 1024;

#[derive(Debug)]
pub struct Read<'a> {
    pub what: What<'a>,
    /// How many characters stand before it.
    pub at: usize,
    /// How deep the expressions in it stand in one another, itself included.
    pub depth: usize,
}

#[derive(Debug)]
pub enum What<'a> {
    /// One that is too deep, and was not kept.
    Deep,
    Number(Kind, &'a str),
    Name(&'a str),
    Call(&'a str, Vec<Read<'a>>),
    /// `!`, `~`, `-` or `+` before another one, or parentheses around it.
    Of(Kind, Box<Read<'a>>),
    Both(Kind, Box<[Read<'a>; 2]>),
    Choice(Box<[Read<'a>; 3]>),
}

struct Parser<'a> {
    source: &'a str,
    words: Vec<Token<'a>>,
    /// What is wrong with the last word, which only counts once everything before it can be read.
    unknown: Option<Unread>,
    /// The place of the next word.
    next: usize,
    depth: usize,
}

/// # Errors
///
/// What is wrong with `source`.
pub fn parse(source: &str) -> Result<Read<'_>, Unread> {
    let (words, unknown) = lexer::words(source);
    let mut parser = Parser {
        source,
        words,
        unknown,
        next: 0,
        depth: 0,
    };
    let read = parser.expression(0)?;
    parser.expect(Kind::End, "<EOF>")?;
    Ok(read)
}

/// How tightly the operator `kind` holds what is around it.
fn hold(kind: Kind) -> Option<u8> {
    Some(match kind {
        Kind::Times | Kind::Over | Kind::Rest => 11,
        Kind::Plus | Kind::Minus => 10,
        Kind::Left | Kind::Right | Kind::RightZeros => 9,
        Kind::Less | Kind::AtMost | Kind::More | Kind::AtLeast => 8,
        Kind::Same | Kind::Other => 7,
        Kind::BitAnd => 6,
        Kind::BitXor => 5,
        Kind::BitOr => 4,
        Kind::And => 3,
        Kind::Or => 2,
        Kind::Ask => 1,
        _ => return None,
    })
}

/// How tightly a sign before an expression holds it.
const SIGN: u8 = 12;

impl<'a> Parser<'a> {
    fn word(&self) -> Token<'a> {
        self.words[self.next]
    }

    /// The next word, which is not the end.
    fn take(&mut self) -> Token<'a> {
        let word = self.word();
        self.next += 1;
        word
    }

    fn takes(&mut self, kind: Kind) -> bool {
        let is_it = self.word().kind == kind;
        self.next += usize::from(is_it);
        is_it
    }

    fn expect(&mut self, kind: Kind, name: &str) -> Result<(), Unread> {
        let word = self.word();
        if word.kind == kind {
            self.next += usize::from(kind != Kind::End);
            return Ok(());
        }
        if word.kind == Kind::Unknown {
            return Err(self.unknown(word));
        }
        let ((line, column), shown) = (word.place, quoted(word.text));
        Err(Unread::new(
            format!(
                "unexpected token {shown} on line ({line}) position ({column}) was expecting one of {name}"
            ),
            word.at,
        ))
    }

    fn unknown(&mut self, word: Token<'_>) -> Unread {
        self.unknown.take().unwrap_or_else(|| no_expression(word))
    }

    /// An expression whose operators hold it at least as tightly as `least`.
    fn expression(&mut self, least: u8) -> Result<Read<'a>, Unread> {
        self.depth += 1;
        // Lucene counts the whole script as one more.
        if self.depth > DEEPEST {
            return Err(Unread::deep(self.source, DEEPEST + 1, self.word().at));
        }
        let mut read = self.operand()?;
        while let Some(hold) = hold(self.word().kind).filter(|hold| *hold >= least) {
            let (kind, at) = (self.take().kind, read.at);
            let what = if kind == Kind::Ask {
                let then = self.expression(0)?;
                self.expect(Kind::Colon, "COLON")?;
                let other = self.expression(hold)?;
                What::Choice(Box::new([read, then, other]))
            } else {
                let right = self.expression(hold + 1)?;
                What::Both(kind, Box::new([read, right]))
            };
            read = whole(what, at);
        }
        self.depth -= 1;
        Ok(read)
    }

    fn operand(&mut self) -> Result<Read<'a>, Unread> {
        let word = self.word();
        let what = match word.kind {
            Kind::Octal | Kind::Hex | Kind::Decimal => What::Number(self.take().kind, word.text),
            Kind::Name => {
                self.next += 1;
                if self.takes(Kind::Open) {
                    What::Call(word.text, self.arguments()?)
                } else {
                    What::Name(word.text)
                }
            }
            Kind::Not | Kind::Flip | Kind::Plus | Kind::Minus => {
                self.next += 1;
                What::Of(word.kind, Box::new(self.expression(SIGN)?))
            }
            Kind::Open => {
                self.next += 1;
                let inner = self.expression(0)?;
                self.expect(Kind::Close, "RP")?;
                What::Of(Kind::Open, Box::new(inner))
            }
            Kind::Unknown => return Err(self.unknown(word)),
            _ => return Err(no_expression(word)),
        };
        Ok(whole(what, word.at))
    }

    fn arguments(&mut self) -> Result<Vec<Read<'a>>, Unread> {
        let mut arguments = Vec::new();
        let starts = matches!(
            self.word().kind,
            Kind::Open
                | Kind::Not
                | Kind::Flip
                | Kind::Plus
                | Kind::Minus
                | Kind::Name
                | Kind::Octal
                | Kind::Hex
                | Kind::Decimal
        );
        if starts {
            arguments.push(self.expression(0)?);
            while self.takes(Kind::Comma) {
                arguments.push(self.expression(0)?);
            }
        }
        self.expect(Kind::Close, "RP")?;
        Ok(arguments)
    }
}

/// `what`, unless it is so deep that dropping it might take more stack than there is.
fn whole(what: What<'_>, at: usize) -> Read<'_> {
    let inner = match &what {
        What::Deep | What::Number(..) | What::Name(_) => 0,
        What::Call(_, of) => deepest(of),
        What::Of(_, of) => of.depth,
        What::Both(_, of) => deepest(&**of),
        What::Choice(of) => deepest(&**of),
    };
    let depth = inner + 1;
    let what = if depth > DEEPEST { What::Deep } else { what };
    Read { what, at, depth }
}

fn deepest(of: &[Read<'_>]) -> usize {
    of.iter().map(|read| read.depth).max().unwrap_or(0)
}

fn no_expression(word: Token<'_>) -> Unread {
    let why = if word.kind == Kind::End {
        "unexpected end of expression".to_owned()
    } else {
        let ((line, column), shown) = (word.place, quoted(word.text));
        format!("invalid sequence of tokens near {shown} on line ({line}) position ({column})")
    };
    Unread {
        why,
        at: word.at,
        cause: Cause::Parser,
    }
}
