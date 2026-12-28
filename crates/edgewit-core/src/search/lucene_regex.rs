//! Lucene's regular expressions (`RegExp`), as OpenSearch's `regexp` query and the `/regex/` of `query_string` read
//! them: always the whole term, `.`, `?`, `*`, `+`, `{n,m}`, `|`, `( )`, `[classes]`, `"literal strings"`, `\d`,
//! `\s`, `\w` and their capitals, and, by flag, `&` (intersection), `#` (nothing), `@` (any string), `<n-m>` (a
//! number in a range) and `~` (complement). Parsed with Lucene's grammar and errors; a term is matched by tracking
//! the set of positions each part can end at, which needs no automaton.
//! <https://docs.opensearch.org/3.10/query-dsl/regex-syntax/>

/// `&`.
pub const INTERSECTION: u32 = 0x0001;
/// `#`.
pub const EMPTY: u32 = 0x0004;
/// `@`.
pub const ANYSTRING: u32 = 0x0008;
/// `<name>`: a named automaton, of which OpenSearch has none.
pub const AUTOMATON: u32 = 0x0010;
/// `<n-m>`.
pub const INTERVAL: u32 = 0x0020;
/// Every flag but `COMPLEMENT`, OpenSearch's default.
pub const ALL: u32 = 0xff;
/// `~`, which Lucene 10 keeps only when asked for.
pub const COMPLEMENT: u32 = 0x1_0000;

/// The largest automaton a user regular expression may imply before it is refused as too complex, matching
/// OpenSearch's `index.max_determinized_states` default. A large bounded repetition such as `a{2000000}` would
/// otherwise make matching a single term cost millions of steps, so an expression past this is refused with
/// OpenSearch's `too_complex_to_determinize_exception`.
pub const MAX_DETERMINIZED_STATES: usize = 10_000;

/// Parses OpenSearch's `flags`: names joined with `|`, in any case; empty is `ALL`.
///
/// # Errors
///
/// OpenSearch's "Unknown regexp flag [x]".
pub fn parse_flags(text: &str) -> Result<u32, String> {
    if text.is_empty() {
        return Ok(ALL);
    }
    text.split('|').try_fold(0, |flags, name| {
        let flag = match name.to_uppercase().as_str() {
            "INTERSECTION" => INTERSECTION,
            "COMPLEMENT" => COMPLEMENT,
            "EMPTY" => EMPTY,
            "ANYSTRING" => ANYSTRING,
            "INTERVAL" => INTERVAL,
            "NONE" => 0,
            "ALL" => ALL,
            _ => return Err(format!("Unknown regexp flag [{name}]")),
        };
        Ok(flags | flag)
    })
}

/// A parsed expression.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Exp {
    Union(Box<Exp>, Box<Exp>),
    Concat(Box<Exp>, Box<Exp>),
    Intersection(Box<Exp>, Box<Exp>),
    Repeat(Box<Exp>, usize, Option<usize>),
    Complement(Box<Exp>),
    /// Literal characters, matched without case when asked.
    Text(Vec<char>),
    /// One character of the class, or of none of it.
    Class(Vec<Item>, bool),
    AnyChar,
    AnyString,
    Nothing,
    /// `<name>`: a named automaton, which OpenSearch has none of.
    Named(String),
    /// A decimal number from `min` to `max`, with exactly `digits` digits or, when 0, any leading zeros.
    Interval(u64, u64, usize),
}

/// A member of a character class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    /// One character, matched without case when asked.
    Char(char),
    /// A range, always matched as written.
    Range(u32, u32),
}

/// A compiled regular expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Regex {
    exp: Exp,
    case_insensitive: bool,
}

impl Regex {
    /// Parses `pattern` with the syntax `flags`.
    ///
    /// # Errors
    ///
    /// Lucene's message, such as "expected ']' at position 2".
    pub fn new(pattern: &str, flags: u32, case_insensitive: bool) -> Result<Self, String> {
        if flags & !COMPLEMENT > ALL {
            return Err("Illegal syntax flag".to_owned());
        }
        let mut parser = Parser {
            chars: pattern.chars().collect(),
            at: 0,
            flags,
        };
        let exp = if parser.chars.is_empty() {
            Exp::Text(Vec::new())
        } else {
            let exp = parser.union()?;
            if parser.more() {
                return Err(format!("end-of-string expected at position {}", parser.at));
            }
            exp
        };
        exp.check()?;
        Ok(Self {
            exp,
            case_insensitive,
        })
    }

    /// A measure of how large an automaton the expression implies ([`MAX_DETERMINIZED_STATES`]). A pattern whose
    /// measure is past that limit is refused rather than matched, because matching it would be too slow.
    #[must_use]
    pub fn states(&self) -> usize {
        self.exp.states()
    }

    /// Whether the whole of `text` matches.
    #[must_use]
    pub fn is_match(&self, text: &str) -> bool {
        let chars: Vec<char> = text.chars().collect();
        let mut from = vec![false; chars.len() + 1];
        from[0] = true;
        self.ends(&self.exp, &chars, &from)[chars.len()]
    }

    /// Whether `text` starts with a match, read as Lucene's `RegexCompletionQuery` does: each byte is a character.
    #[must_use]
    pub fn is_start(&self, text: &str) -> bool {
        let chars: Vec<char> = text.bytes().map(char::from).collect();
        self.ends(&self.exp, &chars, &single(chars.len() + 1, 0))
            .contains(&true)
    }

    /// Where a match of `exp` that starts at any of the positions in `from` can end.
    fn ends(&self, exp: &Exp, text: &[char], from: &[bool]) -> Vec<bool> {
        let mut out = vec![false; from.len()];
        let starts = || {
            from.iter()
                .enumerate()
                .filter(|(_, on)| **on)
                .map(|(at, _)| at)
        };
        match exp {
            Exp::Union(a, b) => {
                let (a, b) = (self.ends(a, text, from), self.ends(b, text, from));
                for (at, slot) in out.iter_mut().enumerate() {
                    *slot = a[at] || b[at];
                }
            }
            Exp::Concat(a, b) => return self.ends(b, text, &self.ends(a, text, from)),
            Exp::Repeat(inner, min, max) => return self.repeat(inner, *min, *max, text, from),
            Exp::Intersection(a, b) => {
                for start in starts() {
                    let one = single(from.len(), start);
                    let (a, b) = (self.ends(a, text, &one), self.ends(b, text, &one));
                    for (at, slot) in out.iter_mut().enumerate() {
                        *slot |= a[at] && b[at];
                    }
                }
            }
            Exp::Complement(inner) => {
                for start in starts() {
                    let matched = self.ends(inner, text, &single(from.len(), start));
                    for (at, slot) in out.iter_mut().enumerate().skip(start) {
                        *slot |= !matched[at];
                    }
                }
            }
            Exp::Text(literal) => {
                for start in starts() {
                    let end = start + literal.len();
                    if text.get(start..end).is_some_and(|part| {
                        part.iter()
                            .zip(literal)
                            .all(|(c, want)| self.same(*c, *want))
                    }) {
                        out[end] = true;
                    }
                }
            }
            Exp::Class(items, negated) => {
                for start in starts() {
                    if let Some(c) = text.get(start)
                        && items.iter().any(|item| self.member(*item, *c)) != *negated
                    {
                        out[start + 1] = true;
                    }
                }
            }
            Exp::AnyChar => {
                for start in starts().filter(|start| *start < text.len()) {
                    out[start + 1] = true;
                }
            }
            Exp::AnyString => {
                if let Some(first) = starts().next() {
                    out[first..].fill(true);
                }
            }
            Exp::Nothing | Exp::Named(_) => {}
            Exp::Interval(min, max, digits) => {
                for start in starts() {
                    let run = text[start..]
                        .iter()
                        .take_while(|c| c.is_ascii_digit())
                        .count();
                    for len in 1..=run {
                        let number: String = text[start..start + len].iter().collect();
                        if in_interval(&number, *min, *max, *digits) {
                            out[start + len] = true;
                        }
                    }
                }
            }
        }
        out
    }

    /// `inner` repeated from `min` to `max` (or any number of) times.
    fn repeat(
        &self,
        inner: &Exp,
        min: usize,
        max: Option<usize>,
        text: &[char],
        from: &[bool],
    ) -> Vec<bool> {
        let mut current = from.to_vec();
        for _ in 0..min {
            current = self.ends(inner, text, &current);
        }
        let mut reached = current.clone();
        let mut frontier = current;
        let mut count = min;
        while max.is_none_or(|max| count < max) {
            let next = self.ends(inner, text, &frontier);
            let fresh: Vec<bool> = next.iter().zip(&reached).map(|(n, r)| *n && !r).collect();
            if !fresh.contains(&true) {
                break;
            }
            for (slot, new) in reached.iter_mut().zip(&fresh) {
                *slot |= new;
            }
            frontier = fresh;
            count += 1;
        }
        reached
    }

    fn same(&self, c: char, want: char) -> bool {
        c == want || (self.case_insensitive && fold(c) == fold(want))
    }

    fn member(&self, item: Item, c: char) -> bool {
        match item {
            Item::Char(want) => self.same(c, want),
            Item::Range(low, high) => (low..=high).contains(&u32::from(c)),
        }
    }
}

impl Exp {
    /// A measure of how large an automaton the expression implies, used to refuse one so large that matching a
    /// term against it would be too slow. A repetition multiplies its inner cost by how many times it may repeat,
    /// so nested repetitions multiply; the arithmetic saturates so that it cannot overflow.
    fn states(&self) -> usize {
        match self {
            Self::Union(a, b) | Self::Concat(a, b) | Self::Intersection(a, b) => {
                a.states().saturating_add(b.states()).saturating_add(1)
            }
            Self::Repeat(inner, min, max) => {
                let times = max.unwrap_or(*min).max(*min).max(1);
                inner.states().saturating_mul(times).saturating_add(1)
            }
            Self::Complement(inner) => inner.states().saturating_add(1),
            Self::Text(chars) => chars.len().max(1),
            Self::Class(..)
            | Self::AnyChar
            | Self::AnyString
            | Self::Nothing
            | Self::Named(_)
            | Self::Interval(..) => 1,
        }
    }

    /// Lucene's errors that only building the automaton finds: a named automaton, which OpenSearch has none of.
    fn check(&self) -> Result<(), String> {
        match self {
            Self::Union(a, b) | Self::Concat(a, b) | Self::Intersection(a, b) => {
                a.check()?;
                b.check()
            }
            Self::Repeat(inner, ..) | Self::Complement(inner) => inner.check(),
            Self::Named(name) => Err(format!("'{name}' not found")),
            _ => Ok(()),
        }
    }
}

/// A start set holding only `at`.
fn single(len: usize, at: usize) -> Vec<bool> {
    let mut one = vec![false; len];
    one[at] = true;
    one
}

fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Whether the digits `number` are in `min..=max`, with exactly `digits` digits when that is not 0.
fn in_interval(number: &str, min: u64, max: u64, digits: usize) -> bool {
    if digits > 0 && number.len() != digits {
        return false;
    }
    let significant = number.trim_start_matches('0');
    significant.len() <= 18 && (min..=max).contains(&significant.parse::<u64>().unwrap_or(0))
}

/// Lucene's recursive descent parser.
struct Parser {
    chars: Vec<char>,
    at: usize,
    flags: u32,
}

mod find;
mod parse;

pub use find::Finder;

#[cfg(test)]
mod tests;
