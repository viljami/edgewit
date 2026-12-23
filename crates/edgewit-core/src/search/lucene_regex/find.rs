//! The longest matches of a Lucene expression inside a text, as `simple_pattern` tokenizers cut it. The expression becomes
//! an automaton, so that a long text takes one pass.

use std::fmt::Write as _;

use regex_automata::{
    Anchored, Input, MatchKind,
    hybrid::dfa::{Cache, DFA},
};

use super::{Exp, Item, Regex};

/// An expression to look for from any place in a text.
#[derive(Debug, Clone)]
pub struct Finder {
    source: String,
    automaton: DFA,
}

impl PartialEq for Finder {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}

impl Eq for Finder {}

impl Regex {
    /// The expression as a [`Finder`].
    ///
    /// # Errors
    ///
    /// Edgewit's message for `&` and `<n-m>`, and for an expression whose automaton is too large.
    pub fn finder(&self) -> Result<Finder, String> {
        let mut source = String::new();
        write(&self.exp, &mut source)?;
        let automaton = DFA::builder()
            .configure(DFA::config().match_kind(MatchKind::All))
            .build(&source)
            .map_err(|error| format!("the regular expression is too large: {error}"))?;
        Ok(Finder { source, automaton })
    }
}

impl Finder {
    /// What [`Finder::longest`] needs for a run of searches.
    #[must_use]
    pub fn cache(&self) -> Cache {
        self.automaton.create_cache()
    }

    /// Where the longest match that starts at byte `from` of `text` ends; `None` when none does.
    pub fn longest(&self, cache: &mut Cache, text: &str, from: usize) -> Option<usize> {
        let input = Input::new(text).range(from..).anchored(Anchored::Yes);
        let end = self.automaton.try_search_fwd(cache, &input).ok()??;
        Some(end.offset())
    }
}

/// Writes `exp` in the syntax of `regex-automata`.
fn write(exp: &Exp, out: &mut String) -> Result<(), String> {
    match exp {
        Exp::Union(a, b) => {
            out.push_str("(?:");
            write(a, out)?;
            out.push('|');
            write(b, out)?;
            out.push(')');
        }
        Exp::Concat(a, b) => {
            write(a, out)?;
            write(b, out)?;
        }
        Exp::Repeat(inner, min, max) => {
            out.push_str("(?:");
            write(inner, out)?;
            let max = max.map_or_else(String::new, |max| max.to_string());
            let _ = write!(out, "){{{min},{max}}}");
        }
        Exp::Text(literal) => literal.iter().for_each(|c| escape(u32::from(*c), out)),
        Exp::Class(items, negated) => {
            out.push_str(if *negated { "[^" } else { "[" });
            for item in items {
                match item {
                    Item::Char(c) => escape(u32::from(*c), out),
                    Item::Range(low, high) => {
                        escape(*low, out);
                        out.push('-');
                        escape(*high, out);
                    }
                }
            }
            out.push(']');
        }
        Exp::AnyChar => out.push_str("(?s:.)"),
        Exp::AnyString => out.push_str("(?s:.*)"),
        Exp::Nothing | Exp::Named(_) => out.push_str("[a&&b]"),
        Exp::Intersection(..) | Exp::Complement(_) | Exp::Interval(..) => {
            return Err(
                "[&], [~] and [<n-m>] in the pattern of a tokenizer are not supported by Edgewit"
                    .to_owned(),
            );
        }
    }
    Ok(())
}

fn escape(c: u32, out: &mut String) {
    let _ = write!(out, "\\x{{{c:X}}}");
}
