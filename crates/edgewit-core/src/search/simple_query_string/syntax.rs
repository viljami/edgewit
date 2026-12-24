//! The simple query syntax, read as Lucene's `SimpleQueryParser` reads it. An operator joins its clause to all that
//! stands before it: `a | b + c` is `(a | b) + c`. A negated clause matches every other document, so `a -b` without
//! `+` finds the documents with `a` and those without `b`. What an operator cannot join is ignored.

use super::{
    super::query_string::ast::{IsGone, Node, Occur, Operator, everything},
    flags::Flags,
};

/// How deep clauses may nest: OpenSearch's limit for parentheses, and here one for `a + b | c + d` too, whose clauses
/// nest as deep as it has changes of operator. OpenSearch has no limit for those, and its process ends.
pub const MAX_DEPTH: usize = 1000;

/// How many edits a fuzzy word may be away at most, and how many a `~` alone allows.
const MAX_EDITS: u32 = 2;

/// The clauses of a text nest deeper than [`MAX_DEPTH`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TooDeep;

/// The clauses of `text`, those without an operator joined by `operator`.
///
/// # Errors
///
/// [`TooDeep`]; any other text parses.
pub fn parse(
    text: &str,
    operator: Operator,
    flags: Flags,
    is_gone: IsGone<'_>,
) -> Result<Vec<(Occur, Node)>, TooDeep> {
    if text.trim() == "*" {
        return Ok(vec![(Occur::Alone, everything())]);
    }
    let chars: Vec<char> = text.chars().collect();
    let parser = Parser {
        closing: closing(&chars, flags),
        chars: &chars,
        operator: match operator {
            Operator::Or => Occur::Should,
            Operator::And => Occur::Must,
        },
        flags,
        is_gone,
    };
    Ok(match parser.group(0, chars.len(), 0)? {
        None => Vec::new(),
        Some(Tree {
            node: Node::Group { clauses, .. },
            ..
        }) => clauses,
        Some(tree) => vec![(Occur::Alone, tree.node)],
    })
}

/// Where the group that opens at each `(` closes, if it does. Quotes do not hide a parenthesis.
fn closing(chars: &[char], flags: Flags) -> Vec<Option<usize>> {
    let mut closing = vec![None; chars.len()];
    let (mut open, mut escaped) = (Vec::new(), false);
    for (at, c) in chars.iter().enumerate() {
        match c {
            _ if escaped => escaped = false,
            '\\' if flags.has(Flags::ESCAPE) => escaped = true,
            '(' => open.push(at),
            ')' => {
                if let Some(start) = open.pop() {
                    closing[start] = Some(at);
                }
            }
            _ => {}
        }
    }
    closing
}

/// A clause and how deep groups nest in it.
struct Tree {
    node: Node,
    depth: usize,
}

struct Parser<'a> {
    chars: &'a [char],
    closing: Vec<Option<usize>>,
    operator: Occur,
    flags: Flags,
    is_gone: IsGone<'a>,
}

/// What is read of a group so far.
#[derive(Default)]
struct State {
    at: usize,
    top: Option<Tree>,
    /// The operators before this clause, and before the one before.
    current: Option<Occur>,
    previous: Option<Occur>,
    negated: bool,
}

impl State {
    /// Joins `node` to the clauses before it.
    fn add(&mut self, mut tree: Tree, default: Occur) {
        if self.negated {
            tree = Tree {
                node: group(vec![
                    (Occur::MustNot, tree.node),
                    (Occur::Should, everything()),
                ]),
                depth: tree.depth + 1,
            };
        }
        let occur = self.current.take().unwrap_or(default);
        let Some(mut top) = self.top.take() else {
            self.top = Some(tree);
            return;
        };
        if self.previous != Some(occur) {
            top = Tree {
                node: group(vec![(occur, top.node)]),
                depth: top.depth + 1,
            };
        }
        if let Node::Group { clauses, .. } = &mut top.node {
            clauses.push((occur, tree.node));
        }
        top.depth = top.depth.max(tree.depth + 1);
        self.previous = Some(occur);
        self.top = Some(top);
    }
}

fn group(clauses: Vec<(Occur, Node)>) -> Node {
    Node::Group {
        field: None,
        clauses,
        boost: None,
    }
}

impl Parser<'_> {
    fn is(&self, at: usize, c: char, flag: Flags) -> bool {
        self.chars.get(at) == Some(&c) && self.flags.has(flag)
    }

    fn is_space(&self, at: usize) -> bool {
        self.flags.has(Flags::WHITESPACE)
            && matches!(self.chars.get(at), Some(' ' | '\t' | '\n' | '\r'))
    }

    /// Whether a word ends before the character `at`.
    fn ends_word(&self, at: usize) -> bool {
        self.is(at, '"', Flags::PHRASE)
            || self.is(at, '|', Flags::OR)
            || self.is(at, '+', Flags::AND)
            || self.is(at, '(', Flags::PRECEDENCE)
            || self.is(at, ')', Flags::PRECEDENCE)
            || self.is_space(at)
    }

    /// The clauses from `start` to `end`, in `depth` parentheses.
    fn group(&self, start: usize, end: usize, depth: usize) -> Result<Option<Tree>, TooDeep> {
        if depth > MAX_DEPTH {
            return Err(TooDeep);
        }
        let mut state = State {
            at: start,
            ..State::default()
        };
        while state.at < end {
            let at = state.at;
            if self.is(at, '-', Flags::NOT) {
                state.negated = !state.negated;
                state.at += 1;
                continue;
            }
            if self.is(at, '(', Flags::PRECEDENCE) {
                self.parentheses(&mut state, end, depth)?;
            } else if self.is(at, '"', Flags::PHRASE) {
                self.phrase(&mut state, end);
            } else if self.is(at, '+', Flags::AND) || self.is(at, '|', Flags::OR) {
                if state.current.is_none() && state.top.is_some() {
                    let is_and = self.chars[at] == '+';
                    state.current = Some(if is_and { Occur::Must } else { Occur::Should });
                }
                state.at += 1;
            } else if self.is(at, ')', Flags::PRECEDENCE) || self.is_space(at) {
                state.at += 1;
            } else {
                self.word(&mut state, end);
            }
            state.negated = false;
            if state.top.as_ref().is_some_and(|top| top.depth > MAX_DEPTH) {
                return Err(TooDeep);
            }
        }
        Ok(state.top)
    }

    /// Joins `node`; an operator before one that is gone is for the next.
    fn add(&self, state: &mut State, node: Node) {
        if !(self.is_gone)(None, &node) {
            state.add(Tree { node, depth: 0 }, self.operator);
        }
    }

    /// A group; a `(` that nothing closes is ignored.
    fn parentheses(&self, state: &mut State, end: usize, depth: usize) -> Result<(), TooDeep> {
        let start = state.at + 1;
        state.at = start;
        let Some(close) = self.closing[start - 1].filter(|close| *close < end) else {
            return Ok(());
        };
        state.at = close + 1;
        if close == start {
            state.current = None;
        } else if let Some(tree) = self.group(start, close, depth + 1)? {
            state.add(tree, self.operator);
        }
        Ok(())
    }

    /// A phrase; a `"` that nothing closes is ignored.
    fn phrase(&self, state: &mut State, end: usize) {
        let start = state.at + 1;
        state.at = start;
        let mut text = String::new();
        let mut at = start;
        while at < end && self.chars[at] != '"' {
            if self.chars[at] == '\\' && self.flags.has(Flags::ESCAPE) {
                at += 1;
            }
            text.extend(self.chars[..end].get(at));
            at += 1;
        }
        if at >= end {
            return;
        }
        state.at = at + 1;
        if at == start {
            state.current = None;
            return;
        }
        let mut slop = 0;
        if at + 2 < end && self.is(at + 1, '~', Flags::NEAR) {
            slop = self.number(state, end);
            // Lucene takes the character after the number for the closing quote.
            state.at += 1;
        }
        let node = Node::Phrase {
            field: None,
            text,
            slop,
            boost: None,
        };
        self.add(state, node);
    }

    /// The number after the `~` that is next, up to the end of the word: 2 if there is nothing, 0 if it is no number.
    fn number(&self, state: &mut State, end: usize) -> u32 {
        let start = state.at + 1;
        state.at = (start..end).find(|at| self.ends_word(*at)).unwrap_or(end);
        let digits: String = self.chars[start..state.at].iter().collect();
        if digits.is_empty() {
            return MAX_EDITS;
        }
        let number: i32 = digits.parse().unwrap_or(0);
        u32::try_from(number).unwrap_or(0)
    }

    /// A word, a prefix with its `*`, or a fuzzy word with its `~`.
    fn word(&self, state: &mut State, end: usize) {
        let mut text = String::new();
        let (mut is_prefix, mut is_fuzzy) = (false, false);
        while state.at < end {
            if self.is(state.at, '\\', Flags::ESCAPE) {
                is_prefix = false;
                state.at += 1;
            } else if self.ends_word(state.at) {
                break;
            } else if !text.is_empty() && self.is(state.at, '~', Flags::FUZZY) {
                is_fuzzy = true;
                break;
            } else {
                is_prefix = !text.is_empty() && self.is(state.at, '*', Flags::PREFIX);
            }
            text.extend(self.chars[..end].get(state.at));
            state.at += 1;
        }
        if text.is_empty() {
            return;
        }
        let edits = if is_fuzzy {
            self.number(state, end).min(MAX_EDITS)
        } else {
            0
        };
        let (field, boost) = (None, None);
        let node = if edits > 0 {
            Node::Fuzzy {
                field,
                text,
                similarity: Some(if edits == 1 { 1.0 } else { 2.0 }),
                boost,
            }
        } else if is_prefix && !is_fuzzy {
            text.pop();
            Node::Pattern {
                field,
                pattern: escape(&text) + "*",
                boost,
            }
        } else {
            Node::Term { field, text, boost }
        };
        self.add(state, node);
    }
}

/// `text` as a pattern that stands for itself.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '*' | '?' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}
