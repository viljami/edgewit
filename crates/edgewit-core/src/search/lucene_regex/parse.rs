//! Lucene's `RegExp` grammar, rule for rule, with its error messages and positions.

use super::{ANYSTRING, AUTOMATON, COMPLEMENT, EMPTY, Exp, INTERSECTION, INTERVAL, Item, Parser};

impl Parser {
    pub(super) fn more(&self) -> bool {
        self.at < self.chars.len()
    }

    fn peek(&self, set: &str) -> bool {
        self.chars.get(self.at).is_some_and(|c| set.contains(*c))
    }

    fn eat(&mut self, c: char) -> bool {
        if self.chars.get(self.at) == Some(&c) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn next(&mut self) -> Result<char, String> {
        let c = *self.chars.get(self.at).ok_or("unexpected end-of-string")?;
        self.at += 1;
        Ok(c)
    }

    fn check(&self, flag: u32) -> bool {
        self.flags & flag != 0
    }

    pub(super) fn union(&mut self) -> Result<Exp, String> {
        let mut exp = self.intersection()?;
        while self.eat('|') {
            exp = Exp::Union(Box::new(exp), Box::new(self.intersection()?));
        }
        Ok(exp)
    }

    fn intersection(&mut self) -> Result<Exp, String> {
        let mut exp = self.concatenation()?;
        while self.check(INTERSECTION) && self.eat('&') {
            exp = Exp::Intersection(Box::new(exp), Box::new(self.concatenation()?));
        }
        Ok(exp)
    }

    fn concatenation(&mut self) -> Result<Exp, String> {
        let mut exp = self.repeat()?;
        while self.more() && !self.peek(")|") && (!self.check(INTERSECTION) || !self.peek("&")) {
            exp = Exp::Concat(Box::new(exp), Box::new(self.repeat()?));
        }
        Ok(exp)
    }

    fn repeat(&mut self) -> Result<Exp, String> {
        let mut exp = self.complement()?;
        while self.peek("?*+{") {
            let (min, max) = if self.eat('?') {
                (0, Some(1))
            } else if self.eat('*') {
                (0, None)
            } else if self.eat('+') {
                (1, None)
            } else {
                self.at += 1;
                self.counts()?
            };
            exp = Exp::Repeat(Box::new(exp), min, max);
        }
        Ok(exp)
    }

    /// The inside of `{n}`, `{n,}` or `{n,m}`, after the `{`.
    fn counts(&mut self) -> Result<(usize, Option<usize>), String> {
        let min = self
            .integer()?
            .ok_or_else(|| format!("integer expected at position {}", self.at))?;
        let max = if self.eat(',') {
            self.integer()?
        } else {
            Some(min)
        };
        if !self.eat('}') {
            return Err(format!("expected '}}' at position {}", self.at));
        }
        if let Some(max) = max
            && min > max
        {
            return Err(format!(
                "invalid repetition range(out of order): {min}..{max}"
            ));
        }
        Ok((min, max))
    }

    /// Digits as a Java `int`, or `None` when there are none.
    fn integer(&mut self) -> Result<Option<usize>, String> {
        let start = self.at;
        while self.peek("0123456789") {
            self.at += 1;
        }
        if start == self.at {
            return Ok(None);
        }
        let digits: String = self.chars[start..self.at].iter().collect();
        digits
            .parse::<i32>()
            .ok()
            .and_then(|n| usize::try_from(n).ok())
            .map(Some)
            .ok_or_else(|| format!("For input string: \"{digits}\""))
    }

    fn complement(&mut self) -> Result<Exp, String> {
        if self.check(COMPLEMENT) && self.eat('~') {
            return Ok(Exp::Complement(Box::new(self.complement()?)));
        }
        self.class()
    }

    fn class(&mut self) -> Result<Exp, String> {
        if !self.eat('[') {
            return self.simple();
        }
        let negated = self.eat('^');
        let mut items = Vec::new();
        loop {
            if self.eat('\\') {
                if self.peek(LETTERS) {
                    items.extend(self.predefined()?);
                } else {
                    items.push(Item::Char(self.next()?));
                }
            } else {
                let c = self.char_exp()?;
                if self.eat('-') {
                    let to = self.char_exp()?;
                    if c > to {
                        return Err(format!(
                            "invalid range: from ({}) cannot be > to ({})",
                            u32::from(c),
                            u32::from(to)
                        ));
                    }
                    items.push(Item::Range(c.into(), to.into()));
                } else {
                    items.push(Item::Char(c));
                }
            }
            if !self.more() || self.peek("]") {
                break;
            }
        }
        if !self.eat(']') {
            return Err(format!("expected ']' at position {}", self.at));
        }
        Ok(Exp::Class(items, negated))
    }

    /// `\d`, `\D`, `\s`, `\S`, `\w`, `\W` or `\\`, after the `\`; any other letter is an error.
    fn predefined(&mut self) -> Result<Vec<Item>, String> {
        const MAX: u32 = 0x10_FFFF;
        let c = self.next()?;
        let ranges: &[(u32, u32)] = match c {
            '\\' => &[(0x5C, 0x5C)],
            'd' => &[(0x30, 0x39)],
            'D' => &[(0, 0x2F), (0x3A, MAX)],
            's' => &[(0x09, 0x0A), (0x0D, 0x0D), (0x20, 0x20)],
            'S' => &[(0, 0x08), (0x0B, 0x0C), (0x0E, 0x1F), (0x21, MAX)],
            'w' => &[(0x30, 0x39), (0x41, 0x5A), (0x5F, 0x5F), (0x61, 0x7A)],
            'W' => &[
                (0, 0x2F),
                (0x3A, 0x40),
                (0x5B, 0x5E),
                (0x60, 0x60),
                (0x7B, MAX),
            ],
            other => return Err(format!("invalid character class \\{other}")),
        };
        Ok(ranges
            .iter()
            .map(|(low, high)| Item::Range(*low, *high))
            .collect())
    }

    fn simple(&mut self) -> Result<Exp, String> {
        if self.eat('.') {
            return Ok(Exp::AnyChar);
        }
        if self.check(EMPTY) && self.eat('#') {
            return Ok(Exp::Nothing);
        }
        if self.check(ANYSTRING) && self.eat('@') {
            return Ok(Exp::AnyString);
        }
        if self.eat('"') {
            let start = self.at;
            while self.more() && !self.peek("\"") {
                self.at += 1;
            }
            if !self.eat('"') {
                return Err(format!("expected '\"' at position {}", self.at));
            }
            return Ok(Exp::Text(self.chars[start..self.at - 1].to_vec()));
        }
        if self.eat('(') {
            if self.eat(')') {
                return Ok(Exp::Text(Vec::new()));
            }
            let exp = self.union()?;
            if !self.eat(')') {
                return Err(format!("expected ')' at position {}", self.at));
            }
            return Ok(exp);
        }
        if (self.check(AUTOMATON) || self.check(INTERVAL)) && self.eat('<') {
            return self.angle();
        }
        if self.peek("\\")
            && self
                .chars
                .get(self.at + 1)
                .is_some_and(|c| LETTERS.contains(*c))
        {
            self.at += 1;
            return Ok(Exp::Class(self.predefined()?, false));
        }
        Ok(Exp::Text(vec![self.char_exp()?]))
    }

    /// `<name>` or `<n-m>`, after the `<`.
    fn angle(&mut self) -> Result<Exp, String> {
        let start = self.at;
        while self.more() && !self.peek(">") {
            self.at += 1;
        }
        if !self.eat('>') {
            return Err(format!("expected '>' at position {}", self.at));
        }
        let inside: String = self.chars[start..self.at - 1].iter().collect();
        let end = self.at - 1;
        let Some(dash) = inside.find('-') else {
            if !self.check(AUTOMATON) {
                return Err(format!("interval syntax error at position {end}"));
            }
            return Ok(Exp::Named(inside));
        };
        if !self.check(INTERVAL) {
            return Err(format!("illegal identifier at position {end}"));
        }
        let (low, high) = (&inside[..dash], &inside[dash + 1..]);
        let number = |text: &str| text.parse::<i32>().ok().and_then(|n| u64::try_from(n).ok());
        match (number(low), number(high)) {
            (Some(min), Some(max)) if dash != 0 && !high.contains('-') => {
                let digits = if low.len() == high.len() {
                    low.len()
                } else {
                    0
                };
                Ok(Exp::Interval(min.min(max), min.max(max), digits))
            }
            _ => Err(format!("interval syntax error at position {end}")),
        }
    }

    /// A character, or `\` and the character it makes literal.
    fn char_exp(&mut self) -> Result<char, String> {
        self.eat('\\');
        self.next()
    }
}

/// The letters `\` may precede outside a literal: Lucene reads them as a character class, or refuses them.
const LETTERS: &str = "\\ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
