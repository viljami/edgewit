//! The parser of expressions, with the precedence of Lucene's grammar.

use super::{Function, Operator, Part};

/// How deep parentheses and operators may be in each other.
const DEEPEST: usize = 200;

/// The operators with two sides, those that bind the least first. Of those that begin the same, the longest come first.
const LEVELS: [&[(&str, Operator)]; 10] = [
    &[("||", Operator::Or)],
    &[("&&", Operator::And)],
    &[("|", Operator::BitOr)],
    &[("^", Operator::BitXor)],
    &[("&", Operator::BitAnd)],
    &[("==", Operator::Equal), ("!=", Operator::Unequal)],
    &[
        ("<=", Operator::LessOrEqual),
        (">=", Operator::MoreOrEqual),
        ("<", Operator::Less),
        (">", Operator::More),
    ],
    &[
        (">>>", Operator::RightUnsigned),
        ("<<", Operator::Left),
        (">>", Operator::Right),
    ],
    &[("+", Operator::Plus), ("-", Operator::Minus)],
    &[
        ("*", Operator::Times),
        ("/", Operator::Over),
        ("%", Operator::Rest),
    ],
];

/// Every operator, the longest first, so that `a << b` is not read as `a < (< b)`.
const SYMBOLS: [&str; 19] = [
    ">>>", "<<", ">>", "<=", ">=", "==", "!=", "&&", "||", "<", ">", "|", "^", "&", "+", "-", "*",
    "/", "%",
];

pub(super) struct Parser<'a> {
    rest: &'a str,
    names: Vec<String>,
    depth: usize,
}

type Parsed = Result<Part, String>;

impl<'a> Parser<'a> {
    pub fn new(text: &'a str) -> Self {
        Self {
            rest: text,
            names: Vec::new(),
            depth: 0,
        }
    }

    /// The whole expression, and the names in it.
    pub fn all(mut self) -> Result<(Part, Vec<String>), String> {
        let root = self.choice()?;
        self.skip();
        if self.rest.is_empty() {
            Ok((root, self.names))
        } else {
            Err(self.unexpected())
        }
    }

    fn unexpected(&self) -> String {
        let next = self.rest.chars().next();
        next.map_or_else(
            || "unexpected end of expression.".to_owned(),
            |next| format!("unexpected character '{next}'."),
        )
    }

    /// Skips spaces and comments.
    fn skip(&mut self) {
        loop {
            self.rest = self.rest.trim_start();
            let end = if self.rest.starts_with("//") {
                self.rest.find('\n')
            } else if self.rest.starts_with("/*") {
                self.rest.find("*/").map(|at| at + 2)
            } else {
                return;
            };
            self.rest = &self.rest[end.unwrap_or(self.rest.len())..];
        }
    }

    fn eat(&mut self, symbol: &str) -> bool {
        self.skip();
        let rest = self.rest.strip_prefix(symbol);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn expect(&mut self, symbol: &str) -> Result<(), String> {
        if self.eat(symbol) {
            Ok(())
        } else {
            Err(self.unexpected())
        }
    }

    fn deeper(&mut self, read: impl FnOnce(&mut Self) -> Parsed) -> Parsed {
        self.depth += 1;
        if self.depth > DEEPEST {
            return Err(format!("it is more than {DEEPEST} levels deep."));
        }
        let part = read(self);
        self.depth -= 1;
        part
    }

    fn choice(&mut self) -> Parsed {
        self.deeper(|parser| {
            let condition = parser.level(0)?;
            if !parser.eat("?") {
                return Ok(condition);
            }
            let yes = parser.choice()?;
            parser.expect(":")?;
            let no = parser.choice()?;
            Ok(Part::Choice(Box::new((condition, yes, no))))
        })
    }

    /// Operators of `level` and of those that bind more.
    fn level(&mut self, level: usize) -> Parsed {
        let Some(operators) = LEVELS.get(level) else {
            return self.unary();
        };
        let mut left = self.level(level + 1)?;
        while let Some(operator) = self.operator(operators) {
            let right = self.level(level + 1)?;
            left = Part::Two(operator, Box::new((left, right)));
        }
        Ok(left)
    }

    fn operator(&mut self, operators: &[(&str, Operator)]) -> Option<Operator> {
        self.skip();
        let symbol = SYMBOLS
            .iter()
            .find(|symbol| self.rest.starts_with(**symbol))?;
        let (_, operator) = operators.iter().find(|(name, _)| name == symbol)?;
        self.rest = &self.rest[symbol.len()..];
        Some(*operator)
    }

    fn unary(&mut self) -> Parsed {
        self.deeper(|parser| {
            if parser.eat("!") {
                Ok(Part::Not(Box::new(parser.unary()?)))
            } else if parser.eat("~") {
                Ok(Part::BitNot(Box::new(parser.unary()?)))
            } else if parser.eat("-") {
                Ok(Part::Negative(Box::new(parser.unary()?)))
            } else if parser.eat("+") {
                parser.unary()
            } else if parser.eat("(") {
                let inner = parser.choice()?;
                parser.expect(")")?;
                Ok(inner)
            } else {
                parser.leaf()
            }
        })
    }

    fn take(&mut self, length: usize) -> &'a str {
        let (taken, rest) = self.rest.split_at(length);
        self.rest = rest;
        taken
    }

    fn while_next(&self, from: usize, is_in: impl Fn(char) -> bool) -> usize {
        let rest = &self.rest[from..];
        from + rest.find(|next| !is_in(next)).unwrap_or(rest.len())
    }

    fn leaf(&mut self) -> Parsed {
        match self.rest.chars().next() {
            Some('0'..='9' | '.') => self.number(),
            Some('a'..='z' | 'A'..='Z' | '_' | '$') => self.name(),
            _ => Err(self.unexpected()),
        }
    }

    fn number(&mut self) -> Parsed {
        let is_digit = |next: char| next.is_ascii_digit();
        let whole = |digits: &str, base: u32| {
            let number = i64::from_str_radix(digits, base);
            number
                .map(Part::Whole)
                .map_err(|_| format!("[{digits}] is not a number."))
        };
        if self.rest.starts_with("0x") || self.rest.starts_with("0X") {
            let end = self.while_next(2, |next| next.is_ascii_hexdigit());
            return whole(&self.take(end)[2..], 16);
        }
        let digits = self.while_next(0, is_digit);
        if digits > 1 && self.rest.starts_with('0') {
            return whole(&self.take(digits)[1..], 8);
        }
        let mut end = digits;
        if self.rest[end..].starts_with('.') {
            end = self.while_next(end + 1, is_digit);
        }
        if self.rest[end..].starts_with(['e', 'E']) {
            let sign = usize::from(self.rest[end + 1..].starts_with(['+', '-']));
            let after = self.while_next(end + 1 + sign, is_digit);
            if after > end + 1 + sign {
                end = after;
            }
        }
        let text = self.take(end);
        text.parse()
            .map(Part::Number)
            .map_err(|_| format!("[{text}] is not a number."))
    }

    /// A name, such as `title` or `doc['price'].value`, or a call.
    fn name(&mut self) -> Parsed {
        let is_in = |next: char| next.is_ascii_alphanumeric() || "_$.".contains(next);
        let mut end = self.while_next(0, is_in);
        while self.rest[end..].starts_with('[') {
            let close = self.rest[end..].find(']').ok_or("a [ is not closed.")?;
            end = self.while_next(end + close + 1, is_in);
        }
        let name = self.take(end).replace('"', "'");
        if !self.eat("(") {
            return Ok(self.named(name));
        }
        let mut values = Vec::new();
        if !self.eat(")") {
            values.push(self.choice()?);
            while self.eat(",") {
                values.push(self.choice()?);
            }
            self.expect(")")?;
        }
        let Some(function) = Function::find(&name) else {
            if values.is_empty() && name.contains('.') {
                return Ok(self.named(format!("{name}()")));
            }
            return Err(format!("Unrecognized function call ({name})."));
        };
        if function.arity() != values.len() {
            return Err(format!(
                "Expected ({}) arguments for function call ({name}), but found ({}).",
                function.arity(),
                values.len()
            ));
        }
        Ok(Part::Call(function, values))
    }

    fn named(&mut self, name: String) -> Part {
        let place = self.names.iter().position(|known| *known == name);
        Part::Name(place.unwrap_or_else(|| {
            self.names.push(name);
            self.names.len() - 1
        }))
    }
}
