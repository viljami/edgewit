//! What Java refuses in a pattern, and where it says so. The crate that searches for patterns refuses less, and other
//! things.

/// Reads `source` as Java does, with its flag `x` if `is_spaced`, and gives the number of its groups.
///
/// # Errors
///
/// The place, in bytes, that Java names in its refusal.
pub(super) fn check(source: &str, is_spaced: bool) -> Result<usize, usize> {
    let mut reader = Reader {
        source,
        at: 0,
        is_spaced,
        groups: 0,
        names: Vec::new(),
    };
    reader.group()?;
    if reader.at < source.len() {
        // A `)` that closes nothing.
        return Err(reader.at.saturating_sub(1));
    }
    Ok(reader.groups)
}

struct Reader<'a> {
    source: &'a str,
    at: usize,
    is_spaced: bool,
    groups: usize,
    /// The names of the groups so far.
    names: Vec<&'a str>,
}

impl<'a> Reader<'a> {
    fn rest(&self) -> &'a str {
        &self.source[self.at..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn take(&mut self) -> Option<char> {
        let letter = self.peek()?;
        self.at += letter.len_utf8();
        Some(letter)
    }

    fn takes(&mut self, text: &str) -> bool {
        let has = self.rest().starts_with(text);
        if has {
            self.at += text.len();
        }
        has
    }

    /// The letters from here on that `is` holds for.
    fn take_while(&mut self, is: impl Fn(char) -> bool) -> &'a str {
        let rest = self.rest();
        let end = rest.find(|letter| !is(letter)).unwrap_or(rest.len());
        self.at += end;
        &rest[..end]
    }

    /// Everything up to the `)` of a group, or the end.
    fn group(&mut self) -> Result<(), usize> {
        // Whether something stands before that can be repeated.
        let mut is_item = false;
        while let Some(letter) = self.peek().filter(|letter| *letter != ')') {
            let start = self.at;
            self.at += letter.len_utf8();
            match letter {
                '*' | '+' | '?' if !is_item => return Err(start),
                '*' | '+' | '?' => {
                    self.manner();
                    is_item = false;
                }
                '{' => {
                    self.times()?;
                    self.manner();
                    is_item = false;
                }
                '|' => is_item = false,
                '(' => is_item = self.opened()?,
                '[' => {
                    self.class()?;
                    is_item = true;
                }
                '\\' => {
                    self.escape(false)?;
                    is_item = true;
                }
                ' ' | '\t' | '\n' | '\x0B' | '\x0C' | '\r' if self.is_spaced => {}
                '#' if self.is_spaced => {
                    self.take_while(|letter| letter != '\n');
                }
                _ => is_item = true,
            }
        }
        Ok(())
    }

    /// The `?` or `+` after a count, which says how eager it is.
    fn manner(&mut self) {
        let _ = self.takes("?") || self.takes("+");
    }

    /// What stands after the `{` of a count.
    fn times(&mut self) -> Result<(), usize> {
        let least = self.number()?.ok_or(self.at)?;
        let most = if self.takes(",") {
            self.number()?
        } else {
            Some(least)
        };
        let end = self.at;
        if !self.takes("}") || most.is_some_and(|most| most < least) {
            return Err(end);
        }
        Ok(())
    }

    /// A number that fits Java's `int`, if one is here.
    fn number(&mut self) -> Result<Option<i32>, usize> {
        let mut number = None;
        while let Some(digit) = self.peek().and_then(|letter| letter.to_digit(10)) {
            let more = number.unwrap_or(0_i32).checked_mul(10);
            let more = more.and_then(|number| number.checked_add_unsigned(digit));
            number = Some(more.ok_or(self.at)?);
            self.at += 1;
        }
        Ok(number)
    }

    /// What stands after a `(`, and the `)`. Whether it can be repeated: flags alone can not.
    fn opened(&mut self) -> Result<bool, usize> {
        if !self.takes("?") {
            self.groups += 1;
        } else if self.takes("<=") || self.takes("<!") {
        } else if self.takes("<") {
            let name = self.name()?;
            if self.names.contains(&name) {
                return Err(self.at - 1);
            }
            self.names.push(name);
            self.groups += 1;
        } else if !["=", "!", ">", ":"].iter().any(|kind| self.takes(kind)) {
            self.take_while(|flag| "idmsuxU".contains(flag));
            if self.takes("-") {
                self.take_while(|flag| "idmsuxU".contains(flag));
            }
            if self.takes(")") {
                return Ok(false);
            }
            if !self.takes(":") {
                return Err(self.at);
            }
        }
        self.group()?;
        if self.takes(")") {
            Ok(true)
        } else {
            Err(self.at)
        }
    }

    /// The name of a group, and its `>`.
    fn name(&mut self) -> Result<&'a str, usize> {
        if !self
            .peek()
            .is_some_and(|letter| letter.is_ascii_alphabetic())
        {
            return Err(self.at);
        }
        let name = self.take_while(|letter| letter.is_ascii_alphanumeric());
        if self.takes(">") {
            Ok(name)
        } else {
            Err(self.at)
        }
    }

    /// What stands after the `[` of a class, and its `]`.
    fn class(&mut self) -> Result<(), usize> {
        self.takes("^");
        let mut is_first = true;
        loop {
            let start = self.at;
            let Some(letter) = self.take() else {
                return Err(self.source.len() - 1);
            };
            let from = match letter {
                ']' if !is_first => return Ok(()),
                '[' => {
                    self.class()?;
                    None
                }
                '&' if self.takes("&") => None,
                '\\' => self.escape(true)?,
                _ => Some(letter),
            };
            is_first = false;
            let goes_on = self.rest().strip_prefix('-');
            let goes_on = goes_on.is_some_and(|after| !after.starts_with([']', '[']));
            let Some(from) = from.filter(|_| goes_on && self.at > start) else {
                continue;
            };
            self.at += 1;
            let start = self.at;
            let to = match self.take() {
                // A kind of letters ends no range.
                Some('\\') => self.escape(true)?.ok_or(start + 1)?,
                Some(to) => to,
                None => return Err(self.source.len()),
            };
            if to < from {
                return Err(self.at - to.len_utf8().min(self.at - start));
            }
        }
    }

    /// What stands after a `\`: the letter it stands for, or none for a kind of letters or a place.
    fn escape(&mut self, in_class: bool) -> Result<Option<char>, usize> {
        let start = self.at;
        let letter = self.take().ok_or(start)?;
        Ok(match letter {
            'Q' => {
                let end = self.rest().find(r"\E");
                self.at = end.map_or(self.source.len(), |end| self.at + end + 2);
                None
            }
            'D' | 'H' | 'S' | 'V' | 'W' | 'd' | 'h' | 's' | 'v' | 'w' => None,
            'A' | 'B' | 'G' | 'R' | 'X' | 'Z' | 'b' | 'z' | '1'..='9' if !in_class => None,
            'k' if !in_class => {
                if !self.takes("<") {
                    return Err(self.at);
                }
                let name = self.name()?;
                if !self.names.contains(&name) {
                    return Err(self.at - 1);
                }
                None
            }
            'p' | 'P' => {
                self.kind()?;
                None
            }
            'N' => {
                if !self.takes("{") {
                    return Err(self.at);
                }
                self.take_while(|letter| letter != '}');
                if !self.takes("}") {
                    return Err(self.at);
                }
                None
            }
            '0' => {
                let digits = octal(self.rest());
                let code = u32::from_str_radix(digits, 8).map_err(|_| self.at)?;
                self.at += digits.len();
                char::from_u32(code)
            }
            'c' => Some(control(self.take().ok_or(start)?)),
            'x' if self.takes("{") => {
                let digits = self.take_while(|letter| letter.is_ascii_hexdigit());
                if digits.is_empty() {
                    return Err(self.at - 1);
                }
                if !self.takes("}") {
                    return Err(self.at);
                }
                char::from_u32(u32::from_str_radix(digits, 16).unwrap_or(u32::MAX))
            }
            'x' => self.hex(2)?,
            'u' => self.hex(4)?,
            'a' => Some('\x07'),
            'e' => Some('\x1B'),
            'f' => Some('\x0C'),
            'n' => Some('\n'),
            'r' => Some('\r'),
            't' => Some('\t'),
            _ if letter.is_ascii_alphanumeric() => return Err(start),
            _ => Some(letter),
        })
    }

    fn hex(&mut self, digits: usize) -> Result<Option<char>, usize> {
        let mut code = 0;
        for _ in 0..digits {
            let digit = self.peek().and_then(|letter| letter.to_digit(16));
            code = code * 16 + digit.ok_or(self.at)?;
            self.at += 1;
        }
        Ok(char::from_u32(code))
    }

    /// The name of a kind of letters after `\p`.
    fn kind(&mut self) -> Result<(), usize> {
        let start = self.at;
        let name = if self.takes("{") {
            self.take_while(|letter| letter != '}')
        } else {
            let letter = self.take().ok_or(start)?;
            &self.source[start..start + letter.len_utf8()]
        };
        if self.source[start..].starts_with('{') && !self.takes("}") {
            return Err(self.source.len());
        }
        let is_known = super::java::is_kind(name)
            || fancy_regex::Regex::new(&format!(r"\p{{{name}}}")).is_ok();
        if is_known { Ok(()) } else { Err(self.at - 1) }
    }
}

/// The digits of a number of base 8 that `rest` starts with, after the `\0`: Java's largest is `\0377`.
pub(super) fn octal(rest: &str) -> &str {
    let most = if rest.starts_with(['0', '1', '2', '3']) {
        3
    } else {
        2
    };
    let is_digit = |letter: &char| letter.is_digit(8);
    let digits = rest.chars().take(most).take_while(is_digit).count();
    &rest[..digits]
}

/// The letter that `\c` and `letter` stand for.
pub(super) fn control(letter: char) -> char {
    char::from_u32(u32::from(letter) ^ 64).unwrap_or(letter)
}

#[cfg(test)]
mod tests;
