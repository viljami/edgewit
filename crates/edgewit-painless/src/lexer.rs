//! The words of a script, as OpenSearch 3.10.1's `PainlessLexer` finds them.

use crate::fault::{Fault, compile};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    /// Punctuation, or a word that no name can be, such as `if`.
    Sign(&'static str),
    /// `int`, `boolean` and the other primitive types.
    Primitive(&'static str),
    Name(String),
    /// The name after a `.`, which may be any word.
    Member(String),
    /// The number after a `.`, as in `list.0`.
    Index(String),
    /// `017`, without its first `0`.
    Octal(String),
    /// `0x1F`, without its `0x`.
    Hex(String),
    /// `12`, `12L`, `12f`.
    Integer(String),
    /// `1.5`, `1e3`, `1.5f`.
    Decimal(String),
    Text(String),
    Regex {
        pattern: String,
        flags: String,
    },
}

/// A token, and where it starts and ends in the script, in bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    pub token: Token,
    pub from: usize,
    pub to: usize,
}

const WORDS: &[&str] = &[
    "if",
    "in",
    "else",
    "while",
    "do",
    "for",
    "continue",
    "break",
    "return",
    "new",
    "try",
    "catch",
    "throw",
    "this",
    "instanceof",
    "true",
    "false",
    "null",
    "def",
];

const PRIMITIVES: &[&str] = &[
    "boolean", "byte", "short", "char", "int", "long", "float", "double",
];

/// Longer ones first.
const SIGNS: &[&str] = &[
    ">>>=", "===", "!==", ">>>", "==~", "<<=", ">>=", "?.", "?:", "::", "->", "=~", "==", "!=",
    "<=", ">=", "<<", ">>", "&&", "||", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "^=", "|=",
    "{", "}", "[", "]", "(", ")", ".", ",", ";", "!", "~", "*", "/", "%", "+", "-", "<", ">", "&",
    "^", "|", "?", ":", "=",
];

/// The tokens of `script`.
///
/// # Errors
///
/// A character that starts no token, and a text or an expression without an end.
pub fn tokens(script: &str) -> Result<Vec<Placed>, Fault> {
    let mut lexer = Lexer {
        script,
        at: 0,
        found: Vec::new(),
    };
    while lexer.skip_blank() {
        lexer.next_token()?;
    }
    Ok(lexer.found)
}

struct Lexer<'a> {
    script: &'a str,
    at: usize,
    found: Vec<Placed>,
}

impl Lexer<'_> {
    fn rest(&self) -> &str {
        &self.script[self.at..]
    }

    fn is_after_dot(&self) -> bool {
        let last = self.found.last();
        last.is_some_and(|last| matches!(last.token, Token::Sign("." | "?.")))
    }

    /// Goes past spaces and comments, which no `.` may have after it; whether something follows.
    fn skip_blank(&mut self) -> bool {
        if self.is_after_dot() {
            return !self.rest().is_empty();
        }
        loop {
            let rest = self.rest();
            let blank = rest.len() - rest.trim_start_matches([' ', '\t', '\n', '\r']).len();
            let skipped = if blank > 0 {
                blank
            } else if rest.starts_with("//") {
                rest.find(['\n', '\r']).map_or(rest.len(), |end| end + 1)
            } else if let Some(rest) = rest.strip_prefix("/*") {
                match rest.find("*/") {
                    Some(end) => end + 4,
                    None => return true,
                }
            } else {
                return !rest.is_empty();
            };
            self.at += skipped;
        }
    }

    fn next_token(&mut self) -> Result<(), Fault> {
        let is_after_dot = self.is_after_dot();
        let first = self.rest().chars().next().unwrap_or_default();
        if first.is_ascii_digit() {
            return if is_after_dot {
                self.index()
            } else {
                self.number();
                Ok(())
            };
        }
        if first == '_' || first.is_ascii_alphabetic() {
            let word = self.run(|letter| letter == '_' || letter.is_ascii_alphanumeric());
            let token = if is_after_dot {
                Token::Member(word)
            } else if let Some(known) = WORDS.iter().find(|known| **known == word) {
                Token::Sign(known)
            } else if let Some(known) = PRIMITIVES.iter().find(|known| **known == word) {
                Token::Primitive(known)
            } else {
                Token::Name(word)
            };
            self.push(token);
            return Ok(());
        }
        if is_after_dot {
            return Err(self.unexpected(first.len_utf8()));
        }
        if first == '"' || first == '\'' {
            return self.text(first);
        }
        if first == '/' && self.is_regex() {
            let regex = self.regex();
            if regex.is_ok() || !self.rest().starts_with("/=") {
                return regex;
            }
        }
        let sign = SIGNS.iter().find(|sign| self.rest().starts_with(**sign));
        let Some(sign) = sign else {
            return Err(self.unexpected(first.len_utf8()));
        };
        let from = self.at;
        self.at += sign.len();
        self.push_from(from, Token::Sign(sign));
        Ok(())
    }

    /// The letters from here for which `fits` holds.
    fn run(&self, fits: impl Fn(char) -> bool) -> String {
        self.rest().chars().take_while(|c| fits(*c)).collect()
    }

    /// Adds `token`, whose text is that of the word from here.
    fn push(&mut self, token: Token) {
        let from = self.at;
        self.at += match &token {
            Token::Sign(word) | Token::Primitive(word) => word.len(),
            Token::Name(word) | Token::Member(word) | Token::Index(word) => word.len(),
            _ => 0,
        };
        self.push_from(from, token);
    }

    fn push_from(&mut self, from: usize, token: Token) {
        self.found.push(Placed {
            token,
            from,
            to: self.at,
        });
    }

    fn index(&mut self) -> Result<(), Fault> {
        let digits = self.run(|digit| digit.is_ascii_digit());
        if digits.len() > 1 && digits.starts_with('0') {
            return Err(self.unexpected(2));
        }
        self.push(Token::Index(digits));
        Ok(())
    }

    fn number(&mut self) {
        let from = self.at;
        let rest = self.rest();
        let count =
            |text: &str, fits: fn(char) -> bool| text.len() - text.trim_start_matches(fits).len();
        let digit = |c: char| c.is_ascii_digit();
        let one_of = |at: usize, letters: &str| {
            let next = rest[at..].chars().next();
            usize::from(next.is_some_and(|next| letters.contains(next)))
        };
        if rest.starts_with("0x") || rest.starts_with("0X") {
            let digits = count(&rest[2..], |c| c.is_ascii_hexdigit());
            if digits > 0 {
                let end = 2 + digits + one_of(2 + digits, "lL");
                let text = rest[2..end].to_owned();
                self.at += end;
                return self.push_from(from, Token::Hex(text));
            }
        }
        let octal = count(&rest[1..], |c| ('0'..='7').contains(&c));
        if rest.starts_with('0') && octal > 0 {
            let end = 1 + octal + one_of(1 + octal, "lL");
            let text = rest[1..end].to_owned();
            self.at += end;
            return self.push_from(from, Token::Octal(text));
        }
        let whole = if rest.starts_with('0') {
            1
        } else {
            count(rest, digit)
        };
        let mut end = whole;
        if rest[end..].starts_with('.') {
            let digits = count(&rest[end + 1..], digit);
            if digits > 0 {
                end += 1 + digits;
            }
        }
        if one_of(end, "eE") == 1 {
            let sign = one_of(end + 1, "+-");
            let digits = count(&rest[end + 1 + sign..], digit);
            if digits > 0 {
                end += 1 + sign + digits;
            }
        }
        let is_whole = end == whole;
        end += one_of(end, if is_whole { "lLfFdD" } else { "fFdD" });
        let text = rest[..end].to_owned();
        self.at += end;
        self.push_from(
            from,
            if is_whole {
                Token::Integer(text)
            } else {
                Token::Decimal(text)
            },
        );
    }

    /// A text between `quote`s, in which `\` stands before a quote or another `\`.
    fn text(&mut self, quote: char) -> Result<(), Fault> {
        let from = self.at;
        let mut text = String::new();
        let mut letters = self.rest().char_indices().skip(1);
        while let Some((at, letter)) = letters.next() {
            if letter == quote {
                self.at += at + 1;
                self.push_from(from, Token::Text(text));
                return Ok(());
            }
            if letter != '\\' {
                text.push(letter);
                continue;
            }
            match letters.next() {
                Some((_, escaped)) if escaped == quote || escaped == '\\' => text.push(escaped),
                Some((at, other)) => {
                    let so_far = &self.rest()[..at + other.len_utf8()];
                    let why = format!(
                        "unexpected character [{so_far}]. The only valid escape sequences in strings starting with \
                         [{quote}] are [\\\\] and [\\{quote}]."
                    );
                    return Err(compile(from, why));
                }
                None => break,
            }
        }
        Err(self.unexpected(self.rest().len()))
    }

    /// Whether a `/` starts a regular expression here: it divides after a value.
    fn is_regex(&self) -> bool {
        !matches!(
            self.found.last().map(|last| &last.token),
            Some(
                Token::Sign("}" | ")")
                    | Token::Name(_)
                    | Token::Member(_)
                    | Token::Index(_)
                    | Token::Octal(_)
                    | Token::Hex(_)
                    | Token::Integer(_)
                    | Token::Decimal(_)
            )
        )
    }

    /// Reads `/pattern/flags`.
    fn regex(&mut self) -> Result<(), Fault> {
        let from = self.at;
        let mut letters = self.rest().char_indices().skip(1);
        while let Some((at, letter)) = letters.next() {
            match letter {
                '\n' => return Err(self.unexpected(at + 1)),
                '\\' if letters.next().is_some_and(|(_, next)| next == '\n') => {
                    return Err(self.unexpected(at + 2));
                }
                '/' if at > 1 => {
                    let pattern = self.rest()[1..at].to_owned();
                    self.at += at + 1;
                    let flags = self.run(|flag| "cilmsUux".contains(flag));
                    self.at += flags.len();
                    self.push_from(from, Token::Regex { pattern, flags });
                    return Ok(());
                }
                _ => {}
            }
        }
        Err(self.unexpected(self.rest().len()))
    }

    /// The refusal of the next `length` bytes.
    fn unexpected(&self, length: usize) -> Fault {
        let text = self.rest().get(..length).unwrap_or(self.rest());
        let text = text
            .replace('\n', "\\n")
            .replace('\r', "\\r")
            .replace('\t', "\\t");
        compile(self.at, format!("unexpected character [{text}]."))
    }
}
