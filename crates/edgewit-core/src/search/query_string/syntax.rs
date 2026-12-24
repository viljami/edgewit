//! The query string syntax, as Lucene's classic query parser reads it: terms, `"phrases"~slop`, `field:` scopes,
//! `(groups)`, `[ranges]` and `{ranges}`, `_exists_:field`, `*` and `?` wildcards, `^boosts`,
//! `+` and `-`, `AND`, `OR`, `NOT`, `&&`, `||`, `!`, `\` escapes, `/regular expressions/` (ADR 0079) and
//! `fuzzy~` terms (ADR 0080).

pub use super::ast::{IsGone, Node, Occur, Operator};
use super::ast::{fuzzy, term, unescape, with_boost};

mod words;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Conj {
    None,
    And,
    Or,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Modifier {
    None,
    Required,
    Not,
}

/// Parses `text` into the clauses of the top-level group.
///
/// # Errors
///
/// Why the text does not parse, as Lucene's parser would say it.
pub fn parse(
    text: &str,
    operator: Operator,
    is_gone: IsGone<'_>,
) -> Result<Vec<(Occur, Node)>, String> {
    let mut parser = Parser {
        chars: text.chars().collect(),
        at: 0,
        operator,
        is_gone,
        field: None,
        depth: 0,
    };
    let clauses = parser.query(false)?;
    parser.skip_spaces();
    if parser.at < parser.chars.len() {
        return Err(format!(
            "Cannot parse '{text}': Encountered \" \")\" \") \"\" at column {}.",
            parser.at
        ));
    }
    Ok(clauses)
}

/// How deep `query_string` groups may nest: OpenSearch's `search.query.max_query_nesting_depth`. A deeper text would
/// overflow the stack of a recursive parser.
const MAX_DEPTH: usize = 200;

struct Parser<'a> {
    chars: Vec<char>,
    at: usize,
    operator: Operator,
    is_gone: IsGone<'a>,
    /// The field that the open groups are written after.
    field: Option<String>,
    /// How many groups are open.
    depth: usize,
}

/// Characters that end a bare term.
const SPECIAL: &[char] = &['(', ')', '[', ']', '{', '}', '"', '^', '~', ':', '/'];

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).copied()
    }

    fn skip_spaces(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.at += 1;
        }
    }

    /// Whether the input continues with the word `word` followed by a space or a parenthesis.
    fn keyword(&self, word: &str) -> bool {
        let len = word.chars().count();
        let matches = self
            .chars
            .get(self.at..self.at + len)
            .is_some_and(|slice| slice.iter().copied().eq(word.chars()));
        matches
            && self
                .chars
                .get(self.at + len)
                .is_none_or(|next| next.is_whitespace() || *next == '(')
    }

    fn eat(&mut self, text: &str) -> bool {
        let len = text.chars().count();
        if self
            .chars
            .get(self.at..self.at + len)
            .is_some_and(|slice| slice.iter().copied().eq(text.chars()))
        {
            self.at += len;
            true
        } else {
            false
        }
    }

    /// Clauses up to the end, or up to the `)` of a group.
    fn query(&mut self, nested: bool) -> Result<Vec<(Occur, Node)>, String> {
        let mut clauses: Vec<(Occur, Node)> = Vec::new();
        let (mut is_first, mut is_alone) = (true, false);
        loop {
            self.skip_spaces();
            match self.peek() {
                None => break,
                Some(')') if nested => break,
                Some(')') => return Err(format!("Encountered \")\" at column {}", self.at)),
                _ => {}
            }
            if let Some(words) = self.words() {
                self.add(&mut clauses, Conj::None, Modifier::None, words);
                is_first = false;
                continue;
            }
            let mut conj = Conj::None;
            if !is_first {
                if self.keyword("AND") || self.eat("&&") {
                    if self.keyword("AND") {
                        self.at += 3;
                    }
                    conj = Conj::And;
                } else if self.keyword("OR") || self.eat("||") {
                    if self.keyword("OR") {
                        self.at += 2;
                    }
                    conj = Conj::Or;
                }
                self.skip_spaces();
            }
            let modifier = if self.eat("+") {
                Modifier::Required
            } else if self.eat("-") || self.eat("!") {
                Modifier::Not
            } else if self.keyword("NOT") {
                self.at += 3;
                Modifier::Not
            } else {
                Modifier::None
            };
            self.skip_spaces();
            if self.peek().is_none() || self.peek() == Some(')') {
                return Err(
                    "Encountered \"<EOF>\": a clause is missing after an operator".to_owned(),
                );
            }
            let node = self.clause()?;
            self.add(&mut clauses, conj, modifier, node);
            if is_first {
                is_alone = modifier == Modifier::None && !clauses.is_empty();
            }
            is_first = false;
        }
        if let ([(occur, _)], true) = (&mut clauses[..], is_alone) {
            *occur = Occur::Alone;
        }
        Ok(clauses)
    }

    /// Lucene's `QueryParserBase.addClause`.
    fn add(&self, clauses: &mut Vec<(Occur, Node)>, conj: Conj, modifier: Modifier, node: Node) {
        if let Some((last, _)) = clauses.last_mut() {
            if conj == Conj::And && *last != Occur::MustNot {
                *last = Occur::Must;
            }
            if self.operator == Operator::And && conj == Conj::Or && *last != Occur::MustNot {
                *last = Occur::Should;
            }
        }
        if (self.is_gone)(self.field.as_deref(), &node) {
            return;
        }
        let prohibited = modifier == Modifier::Not;
        let required = match self.operator {
            Operator::Or => modifier == Modifier::Required || (conj == Conj::And && !prohibited),
            Operator::And => !prohibited && conj != Conj::Or,
        };
        let occur = if prohibited {
            Occur::MustNot
        } else if required {
            Occur::Must
        } else {
            Occur::Should
        };
        clauses.push((occur, node));
    }

    /// One clause: `field:` and what follows, a group, a phrase, a range or a term, then `~` and `^`.
    fn clause(&mut self) -> Result<Node, String> {
        let mut field = None;
        if !matches!(self.peek(), Some('(' | '"' | '[' | '{')) {
            let start = self.at;
            let word = self.word();
            if self.peek() == Some(':') && !word.is_empty() {
                if word != "*" && matches!(term(None, &word), Node::Pattern { .. }) {
                    return Err(format!(
                        "Encountered \" \":\" \": \"\" at column {}.",
                        self.at
                    ));
                }
                self.at += 1;
                self.skip_spaces();
                field = Some(unescape(&word));
            } else {
                self.at = start;
            }
        }
        let mut slopped = false;
        let node = match self.peek() {
            Some('(') => {
                self.at += 1;
                self.depth += 1;
                if self.depth > MAX_DEPTH {
                    return Err(too_deep(MAX_DEPTH, self.depth));
                }
                self.skip_spaces();
                if self.peek() == Some(')') {
                    return Err("Encountered \")\": expected a clause".to_owned());
                }
                let inner = field.clone().or_else(|| self.field.clone());
                let outer = std::mem::replace(&mut self.field, inner);
                let clauses = self.query(true)?;
                self.field = outer;
                self.depth -= 1;
                if !self.eat(")") {
                    return Err("Encountered \"<EOF>\": expected \")\"".to_owned());
                }
                Node::Group {
                    field: field.clone(),
                    clauses,
                    boost: None,
                }
            }
            Some('"') => {
                let text = self.quoted()?;
                let slop = if self.eat("~") { self.integer() } else { 0 };
                Node::Phrase {
                    field: field.clone(),
                    text,
                    slop,
                    boost: None,
                }
            }
            Some('[' | '{') => self.range(field.clone())?,
            Some('>' | '<') if field.is_some() => {
                let node = self.compared(field.clone())?;
                self.fuzzy_slop(node, &mut slopped)
            }
            Some('/') => {
                let node = Node::Regex {
                    field: field.clone(),
                    pattern: self.regex()?,
                    boost: None,
                };
                self.fuzzy_slop(node, &mut slopped)
            }
            _ => {
                let raw = self.word();
                if raw.is_empty() {
                    return Err(format!(
                        "Encountered \"{}\" at column {}",
                        self.peek().unwrap_or(' '),
                        self.at
                    ));
                }
                self.fuzzy_slop(term(field.clone(), &raw), &mut slopped)
            }
        };
        if self.eat("^") {
            let boost = self.number().ok_or("a boost must be a number")?;
            let node = if slopped || matches!(node, Node::Phrase { .. }) {
                node
            } else {
                self.fuzzy_slop(node, &mut slopped)
            };
            return Ok(with_boost(node, boost));
        }
        Ok(node)
    }

    /// The text of `/regex/`, from its opening `/`: anything up to the next `/` that `\` does not escape.
    fn regex(&mut self) -> Result<String, String> {
        let start = self.at;
        self.at += 1;
        let mut pattern = String::new();
        loop {
            match (self.peek(), self.chars.get(self.at + 1)) {
                (None, _) => {
                    let seen: String = self.chars[start..].iter().collect();
                    return Err(format!(
                        "Lexical error at line 1, column {}.  Encountered: <EOF> after prefix \"{seen}\"",
                        self.chars.len() + 1
                    ));
                }
                (Some('/'), _) => {
                    self.at += 1;
                    return Ok(pattern);
                }
                (Some('\\'), Some('/')) => {
                    pattern.push_str("\\/");
                    self.at += 2;
                }
                (Some(c), _) => {
                    pattern.push(c);
                    self.at += 1;
                }
            }
        }
    }

    /// `node`, made fuzzy by a `~` and its optional similarity if one follows; `slopped` notes the `~`, which Lucene
    /// reads at most once, before or after a boost.
    fn fuzzy_slop(&mut self, node: Node, slopped: &mut bool) -> Node {
        if !self.eat("~") {
            return node;
        }
        *slopped = true;
        let similarity = self.number();
        fuzzy(node, similarity)
    }

    /// A bare word: up to a space or a special character, `\` escapes kept.
    fn word(&mut self) -> String {
        let mut word = String::new();
        while let Some(c) = self.peek() {
            if c == '\\' {
                word.push(c);
                self.at += 1;
                if let Some(next) = self.peek() {
                    word.push(next);
                    self.at += 1;
                }
                continue;
            }
            if c.is_whitespace() || SPECIAL.contains(&c) {
                break;
            }
            word.push(c);
            self.at += 1;
        }
        word
    }

    /// The word after `field:` that starts with `>` or `<` (see [`super::comparison`]). Edgewit also takes a quoted
    /// bound, a time (`>10:30`) and date math (`>now/d`) here, which OpenSearch refuses or reads as further clauses.
    fn compared(&mut self, field: Option<String>) -> Result<Node, String> {
        let start = self.at;
        self.at += 1;
        self.eat("=");
        if self.peek() == Some('"') {
            let mut text: String = self.chars[start..self.at].iter().collect();
            text += &self.quoted()?;
            return Ok(Node::Term {
                field,
                text,
                boost: None,
            });
        }
        self.at = start;
        let mut raw = self.word();
        while let Some(joint @ (':' | '/')) = self.peek() {
            self.at += 1;
            raw.push(joint);
            raw += &self.word();
        }
        Ok(term(field, &raw))
    }

    fn quoted(&mut self) -> Result<String, String> {
        self.at += 1;
        let mut text = String::new();
        loop {
            match self.peek() {
                None => return Err("Lexical error: unterminated quoted string".to_owned()),
                Some('"') => {
                    self.at += 1;
                    return Ok(text);
                }
                Some('\\') => {
                    self.at += 1;
                    if let Some(next) = self.peek() {
                        text.push(next);
                        self.at += 1;
                    }
                }
                Some(c) => {
                    text.push(c);
                    self.at += 1;
                }
            }
        }
    }

    /// A whole number, such as a slop; 0 when there is none.
    fn integer(&mut self) -> u32 {
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
        }
        self.chars[start..self.at]
            .iter()
            .collect::<String>()
            .parse()
            .unwrap_or(0)
    }

    fn number(&mut self) -> Option<f32> {
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '.') {
            self.at += 1;
        }
        self.chars[start..self.at]
            .iter()
            .collect::<String>()
            .parse()
            .ok()
    }

    /// A range bound: a quoted string or a word; `*` is open.
    fn bound(&mut self) -> Result<Option<String>, String> {
        self.skip_spaces();
        let value = if self.peek() == Some('"') {
            self.quoted()?
        } else {
            unescape(&self.bounded_word())
        };
        Ok((value != "*").then_some(value))
    }

    /// A word inside a range, which may hold `:` (a time) but not `]` or `}`.
    fn bounded_word(&mut self) -> String {
        let mut word = String::new();
        while let Some(c) = self.peek() {
            if c.is_whitespace() || c == ']' || c == '}' {
                break;
            }
            word.push(c);
            self.at += 1;
        }
        word
    }

    fn range(&mut self, field: Option<String>) -> Result<Node, String> {
        let include_lower = self.peek() == Some('[');
        self.at += 1;
        let lower = self.bound()?;
        self.skip_spaces();
        if !self.eat("TO") {
            return Err("a range needs TO between its bounds".to_owned());
        }
        let upper = self.bound()?;
        self.skip_spaces();
        let include_upper = match self.peek() {
            Some(']') => true,
            Some('}') => false,
            _ => return Err("a range must end with ] or }".to_owned()),
        };
        self.at += 1;
        Ok(Node::Range {
            field,
            lower,
            upper,
            include_lower,
            include_upper,
            boost: None,
        })
    }
}

/// OpenSearch's reason for groups nested `depth` deep where `max_depth` is the most allowed.
#[must_use]
fn too_deep(max_depth: usize, depth: usize) -> String {
    format!(
        "Query string parenthesis nesting depth exceeds max allowed depth {max_depth} \
         (search.query.max_query_nesting_depth); actual depth: {depth}"
    )
}
