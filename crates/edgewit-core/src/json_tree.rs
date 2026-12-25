//! JSON parsed with the position of every value and key, for OpenSearch's `[line:col]` parse errors (search request
//! bodies, ADR 0008). Object fields keep their document order.

use serde_json::{Map, Number, Value};

use crate::document::object::twice;

/// A 1-based line and column (in characters), as OpenSearch reports them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub line: usize,
    pub col: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub pos: Pos,
    /// The value's last character, such as an object's closing brace.
    pub end: Pos,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Null,
    Bool(bool),
    Number(Number),
    String(String),
    Array(Vec<Node>),
    Object(Vec<Field>),
}

/// An object field: the key's position, its name and its value.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub pos: Pos,
    pub name: String,
    pub value: Node,
}

/// The name of the token that `value` starts with, as [`Node::token`].
#[must_use]
pub fn token_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "VALUE_NULL",
        Value::Bool(_) => "VALUE_BOOLEAN",
        Value::Number(_) => "VALUE_NUMBER",
        Value::String(_) => "VALUE_STRING",
        Value::Array(_) => "START_ARRAY",
        Value::Object(_) => "START_OBJECT",
    }
}

impl Node {
    /// Where the value's last token starts: the closing brace or bracket, or the value itself.
    #[must_use]
    pub const fn closes(&self) -> Pos {
        match self.kind {
            Kind::Array(_) | Kind::Object(_) => self.end,
            _ => self.pos,
        }
    }

    /// OpenSearch's (Jackson's) name for the token this value starts with.
    #[must_use]
    pub fn token(&self) -> &'static str {
        match &self.kind {
            Kind::Null => "VALUE_NULL",
            Kind::Bool(_) => "VALUE_BOOLEAN",
            Kind::Number(_) => "VALUE_NUMBER",
            Kind::String(_) => "VALUE_STRING",
            Kind::Array(_) => "START_ARRAY",
            Kind::Object(_) => "START_OBJECT",
        }
    }

    /// The value without positions.
    #[must_use]
    pub fn to_value(&self) -> Value {
        match &self.kind {
            Kind::Null => Value::Null,
            Kind::Bool(flag) => Value::Bool(*flag),
            Kind::Number(number) => Value::Number(number.clone()),
            Kind::String(text) => Value::String(text.clone()),
            Kind::Array(items) => Value::Array(items.iter().map(Self::to_value).collect()),
            Kind::Object(fields) => Value::Object(
                fields
                    .iter()
                    .map(|field| (field.name.clone(), field.value.to_value()))
                    .collect::<Map<_, _>>(),
            ),
        }
    }

    /// The value as text: a string as it is, anything else as JSON.
    #[must_use]
    pub fn as_text(&self) -> String {
        self.as_str().map_or_else(|| self.to_text(), str::to_owned)
    }

    /// The value as JSON without spaces, its fields in their order.
    #[must_use]
    pub fn to_text(&self) -> String {
        match &self.kind {
            Kind::Array(items) => {
                let items: Vec<String> = items.iter().map(Self::to_text).collect();
                format!("[{}]", items.join(","))
            }
            Kind::Object(fields) => {
                let field = |field: &Field| {
                    let name = Value::from(field.name.as_str());
                    format!("{name}:{}", field.value.to_text())
                };
                let fields: Vec<String> = fields.iter().map(field).collect();
                format!("{{{}}}", fields.join(","))
            }
            _ => self.to_value().to_string(),
        }
    }

    /// The fields of an object, `None` for any other value.
    #[must_use]
    pub fn fields(&self) -> Option<&[Field]> {
        match &self.kind {
            Kind::Object(fields) => Some(fields),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match &self.kind {
            Kind::String(text) => Some(text),
            _ => None,
        }
    }
}

/// Parses `text` as one JSON value.
///
/// # Errors
///
/// A message naming the first syntax error, or name that an object has twice, and where it is.
pub fn parse(text: &str) -> Result<Node, String> {
    whole(Parser::new(text))
}

/// [`parse`] for a text in which an object may have a name twice.
///
/// # Errors
///
/// A message naming the first syntax error and where it is.
pub fn parse_repeated(text: &str) -> Result<Node, String> {
    whole(Parser {
        may_repeat: true,
        ..Parser::new(text)
    })
}

fn whole(mut parser: Parser<'_>) -> Result<Node, String> {
    parser.skip_space();
    let node = parser.value(0)?;
    parser.skip_space();
    match parser.peek() {
        None => Ok(node),
        Some(c) => Err(parser.error(&format!("unexpected character [{c}] after the value"))),
    }
}

/// Parses the first JSON value of `text`, whatever follows it; `None` when there is nothing.
///
/// # Errors
///
/// Those of [`parse`].
pub fn parse_first(text: &str) -> Result<Option<Node>, String> {
    let mut parser = Parser::new(text);
    parser.skip_space();
    if parser.peek().is_none() {
        return Ok(None);
    }
    parser.value(0).map(Some)
}

/// Deeper nesting is refused, so a hostile body cannot exhaust the stack.
const MAX_DEPTH: usize = 128;

/// The first of `fields` whose name one before it has.
fn repeated(fields: &[Field]) -> Option<&Field> {
    let mut sorted: Vec<&Field> = fields.iter().collect();
    sorted.sort_by_key(|field| (&field.name, field.pos));
    let pairs = sorted.windows(2);
    let again = pairs.filter(|pair| pair[0].name == pair[1].name);
    again.map(|pair| pair[1]).min_by_key(|field| field.pos)
}

struct Parser<'a> {
    chars: Vec<(usize, char)>,
    text: &'a str,
    at: usize,
    line: usize,
    col: usize,
    /// Whether an object may have a name twice.
    may_repeat: bool,
}

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            chars: text.char_indices().collect(),
            text,
            at: 0,
            line: 1,
            col: 1,
            may_repeat: false,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.at).map(|&(_, c)| c)
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.at += 1;
        if c == '\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(c)
    }

    fn pos(&self) -> Pos {
        Pos {
            line: self.line,
            col: self.col,
        }
    }

    fn error(&self, what: &str) -> String {
        format!("{what} at [{}:{}]", self.line, self.col)
    }

    fn skip_space(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) {
            self.bump();
        }
    }

    fn expect(&mut self, wanted: char) -> Result<(), String> {
        self.skip_space();
        if self.peek() == Some(wanted) {
            self.bump();
            Ok(())
        } else {
            Err(self.error(&format!("expected [{wanted}]")))
        }
    }

    fn value(&mut self, depth: usize) -> Result<Node, String> {
        if depth > MAX_DEPTH {
            return Err(self.error("nesting too deep"));
        }
        let pos = self.pos();
        let kind = match self.peek() {
            Some('{') => self.object(depth)?,
            Some('[') => self.array(depth)?,
            Some('"') => Kind::String(self.string()?),
            Some('t') => self.literal("true", Kind::Bool(true))?,
            Some('f') => self.literal("false", Kind::Bool(false))?,
            Some('n') => self.literal("null", Kind::Null)?,
            Some('-' | '0'..='9') => self.number()?,
            Some(c) => return Err(self.error(&format!("unexpected character [{c}]"))),
            None => return Err(self.error("unexpected end of input")),
        };
        let end = Pos {
            line: self.line,
            col: self.col.saturating_sub(1),
        };
        Ok(Node { pos, end, kind })
    }

    fn object(&mut self, depth: usize) -> Result<Kind, String> {
        self.bump();
        let mut fields = Vec::new();
        self.skip_space();
        if self.peek() == Some('}') {
            self.bump();
            return Ok(Kind::Object(fields));
        }
        loop {
            self.skip_space();
            let pos = self.pos();
            if self.peek() != Some('"') {
                return Err(self.error("expected a field name"));
            }
            let name = self.string()?;
            self.expect(':')?;
            self.skip_space();
            let value = self.value(depth + 1)?;
            fields.push(Field { pos, name, value });
            self.skip_space();
            match self.bump() {
                Some(',') => {}
                Some('}') => {
                    return match repeated(&fields) {
                        Some(Field { name, pos, .. }) if !self.may_repeat => {
                            Err(format!("{} at [{}:{}]", twice(name), pos.line, pos.col))
                        }
                        _ => Ok(Kind::Object(fields)),
                    };
                }
                _ => return Err(self.error("expected [,] or [}]")),
            }
        }
    }

    fn array(&mut self, depth: usize) -> Result<Kind, String> {
        self.bump();
        let mut items = Vec::new();
        self.skip_space();
        if self.peek() == Some(']') {
            self.bump();
            return Ok(Kind::Array(items));
        }
        loop {
            self.skip_space();
            items.push(self.value(depth + 1)?);
            self.skip_space();
            match self.bump() {
                Some(',') => {}
                Some(']') => return Ok(Kind::Array(items)),
                _ => return Err(self.error("expected [,] or []]")),
            }
        }
    }

    fn literal(&mut self, word: &str, kind: Kind) -> Result<Kind, String> {
        for wanted in word.chars() {
            if self.peek() != Some(wanted) {
                return Err(self.error("unrecognized token"));
            }
            self.bump();
        }
        Ok(kind)
    }

    /// A token's text from the current char to the end of the scanned span, decoded by `serde_json`.
    fn span(&self, start: usize) -> &str {
        let from = self.chars[start].0;
        let to = self
            .chars
            .get(self.at)
            .map_or(self.text.len(), |&(at, _)| at);
        &self.text[from..to]
    }

    fn number(&mut self) -> Result<Kind, String> {
        let start = self.at;
        while matches!(self.peek(), Some('-' | '+' | '.' | 'e' | 'E' | '0'..='9')) {
            self.bump();
        }
        serde_json::from_str::<Number>(self.span(start))
            .map(Kind::Number)
            .map_err(|_| self.error("malformed number"))
    }

    fn string(&mut self) -> Result<String, String> {
        let start = self.at;
        self.bump();
        loop {
            match self.bump() {
                Some('"') => break,
                Some('\\') => {
                    self.bump();
                }
                Some(c) if u32::from(c) < 0x20 => {
                    return Err(self.error("unescaped control character in a string"));
                }
                Some(_) => {}
                None => return Err(self.error("unterminated string")),
            }
        }
        serde_json::from_str::<String>(self.span(start)).map_err(|_| self.error("malformed string"))
    }
}

#[cfg(test)]
mod tests;
