//! The parser of mustache.java 0.9.14 (`MustacheParser.compile`), whose every turn decides which whitespace stays.

use super::{
    Node, at_line,
    reader::{Delimiters, Reader},
};

/// How deep sections may stand in each other. OpenSearch runs out of stack.
const MAX_DEPTH: usize = 100;

/// Parses a template.
pub(super) fn parse(source: &str) -> Result<Vec<Node>, String> {
    let mut parser = Parser {
        reader: Reader::new(source),
        partial: None,
    };
    let mut level = Level::new(Delimiters::default(), true);
    parser.level(&mut level, None, 0)?;
    match parser.partial {
        Some(name) => Err(format!(
            "Partial templates are not supported in OpenSearch Mustache scripts: [{name}]"
        )),
        None => Ok(level.nodes),
    }
}

struct Parser {
    reader: Reader,
    /// The first partial of the template, which is refused once the rest has parsed.
    partial: Option<String>,
}

/// The template itself, or the inside of a section.
struct Level {
    nodes: Vec<Node>,
    /// The text read and not in `nodes` yet.
    text: String,
    delimiters: Delimiters,
    starts_line: bool,
    is_blank: bool,
    /// Whether a line with only sections' tags may go.
    drops_line: bool,
}

impl Level {
    const fn new(delimiters: Delimiters, starts_line: bool) -> Self {
        Self {
            nodes: Vec::new(),
            text: String::new(),
            delimiters,
            starts_line,
            is_blank: true,
            drops_line: false,
        }
    }

    /// Moves the text read to the nodes.
    fn write(&mut self) {
        let text = std::mem::take(&mut self.text);
        match self.nodes.last_mut() {
            _ if text.is_empty() => {}
            Some(Node::Text(last)) => last.push_str(&text),
            _ => self.nodes.push(Node::Text(text)),
        }
    }

    fn end_line(&mut self, has_return: bool) {
        if !(self.drops_line && self.is_blank) {
            self.text.push_str(if has_return { "\r\n" } else { "\n" });
        }
        self.write();
        self.drops_line = false;
        self.is_blank = true;
        self.starts_line = true;
    }

    fn push(&mut self, node: Node) {
        self.write();
        self.nodes.push(node);
    }
}

impl Parser {
    /// Reads `level` to its end: that of the template, or for a section the tag that closes `section`.
    fn level(
        &mut self,
        level: &mut Level,
        section: Option<&str>,
        depth: usize,
    ) -> Result<(), String> {
        let first_line = self.reader.line;
        let mut has_return = false;
        while let Some(ch) = self.reader.next() {
            match ch {
                '\r' => {
                    has_return = true;
                    continue;
                }
                '\n' => {
                    self.reader.line += 1;
                    self.reader.column = 0;
                    level.end_line(has_return);
                    continue;
                }
                _ => has_return = false,
            }
            if level.delimiters.open.first() == Some(&ch) && self.reader.opens(&level.delimiters) {
                if self.tag(level, section, depth)? {
                    return Ok(());
                }
                level.starts_line = false;
            } else {
                level.is_blank &= matches!(ch, ' ' | '\t');
                level.text.push(ch);
            }
        }
        level.write();
        match section {
            Some(name) => Err(refused(
                &format!("Failed to close '{name}' tag"),
                first_line,
            )),
            None => Ok(()),
        }
    }

    /// Reads a tag, and says whether it closes `section`.
    fn tag(
        &mut self,
        level: &mut Level,
        section: Option<&str>,
        depth: usize,
    ) -> Result<bool, String> {
        let tag = self.reader.tag(&level.delimiters);
        let line = self.reader.line;
        let mut rest = tag.text.chars();
        let Some(sign) = rest.next() else {
            return Err(refused("Empty mustache", line));
        };
        let name = java_trim(rest.as_str());
        match sign {
            '#' | '^' | '<' | '?' | '$' => self.section(level, sign, name, depth)?,
            '/' => {
                if !(level.starts_line && level.is_blank) {
                    level.write();
                }
                if section != Some(name) {
                    let open = section.unwrap_or("null");
                    return Err(refused(
                        &format!(
                            "Mismatched start/end tags: {open} != {name} in query-template:{line}"
                        ),
                        line,
                    ));
                }
                return Ok(true);
            }
            '>' => {
                if !name.starts_with('*') {
                    self.partial.get_or_insert_with(|| name.to_owned());
                }
                level.push(Node::Nothing);
            }
            '{' => {
                let name = self.unescaped(level, name)?.to_owned();
                level.push(Node::Value {
                    name,
                    escape: false,
                    line,
                });
            }
            '&' => level.push(Node::Value {
                name: name.to_owned(),
                escape: false,
                line,
            }),
            // The library puts the text before a comment after it, which counts for what is in `toJson`.
            '!' => {
                level.nodes.push(Node::Nothing);
                level.write();
            }
            '%' => level.write(),
            '=' => {
                level.write();
                level.delimiters = delimiters(name, line)?;
            }
            _ if !tag.is_closed => return Err(refused("Improperly closed variable", line)),
            _ => level.push(Node::Value {
                name: java_trim(&tag.text).to_owned(),
                escape: true,
                line,
            }),
        }
        Ok(false)
    }

    /// The name in `{{{name}}}`, whose last brace is read here, or with other delimiters at the end of `name`.
    fn unescaped<'a>(&mut self, level: &Level, name: &'a str) -> Result<&'a str, String> {
        match level.delimiters.close.get(1) {
            Some('}') if self.reader.skip('}') => Ok(name),
            None | Some('}') => {
                let line = self.reader.line;
                let column = self.reader.column + 1;
                Err(refused(
                    &format!(
                        "Improperly closed variable: {name} in query-template:{line}@{column}"
                    ),
                    line,
                ))
            }
            Some(_) => Ok(name
                .char_indices()
                .last()
                .map_or(name, |(last, _)| &name[..last])),
        }
    }

    fn section(
        &mut self,
        level: &mut Level,
        sign: char,
        name: &str,
        depth: usize,
    ) -> Result<(), String> {
        let line = self.reader.line;
        if depth == MAX_DEPTH {
            return Err(refused(
                &format!("More than {MAX_DEPTH} sections in each other"),
                line,
            ));
        }
        let starts_line = level.starts_line && level.is_blank;
        let mut inner = Level::new(level.delimiters.clone(), starts_line);
        inner.drops_line = true;
        let column = std::mem::take(&mut self.reader.column);
        self.level(&mut inner, Some(name), depth + 1)?;
        self.reader.column = column;
        level.starts_line = starts_line;
        level.drops_line = self.reader.line != line;
        if level.is_blank && level.drops_line {
            level.text.clear();
        }
        level.write();
        let node = match sign {
            '#' => function(name, inner.nodes, line)?,
            '^' => Node::Section {
                name: name.to_owned(),
                inverted: true,
                line,
                nodes: inner.nodes,
            },
            '<' => {
                self.partial.get_or_insert_with(|| name.to_owned());
                Node::Nothing
            }
            _ => Node::Block(inner.nodes),
        };
        level.nodes.push(node);
        Ok(())
    }
}

/// `{{#name}}`, or what OpenSearch gives a meaning of its own.
fn function(name: &str, nodes: Vec<Node>, line: u32) -> Result<Node, String> {
    let delimiter = if name.eq_ignore_ascii_case("join") {
        Some(",".to_owned())
    } else {
        name.strip_prefix("join delimiter='")
            .and_then(|rest| rest.strip_suffix('\''))
            .map(str::to_owned)
    };
    Ok(if name.eq_ignore_ascii_case("toJson") {
        Node::Json {
            name: identifier("toJson", &nodes)?,
            line,
        }
    } else if let Some(delimiter) = delimiter {
        Node::Join {
            name: identifier("join", &nodes)?,
            delimiter,
            line,
            nodes,
        }
    } else if name.eq_ignore_ascii_case("url") {
        Node::Url(nodes)
    } else {
        Node::Section {
            name: name.to_owned(),
            inverted: false,
            line,
            nodes,
        }
    })
}

/// The name inside `toJson` and `join`: their text. The library takes one tag for a name too, one that no value has.
fn identifier(function: &str, nodes: &[Node]) -> Result<Option<String>, String> {
    match nodes {
        [Node::Text(name)] => Ok(Some(name.clone())),
        // Text after a tag belongs to it.
        [tag, rest @ ..]
            if !matches!(tag, Node::Text(_)) && matches!(rest, [] | [Node::Text(_)]) =>
        {
            Ok(None)
        }
        _ => Err(format!(
            "Mustache function [{function}] must contain one and only one identifier"
        )),
    }
}

fn delimiters(definition: &str, line: u32) -> Result<Delimiters, String> {
    let parts: Vec<&str> = definition.split_ascii_whitespace().collect();
    match parts.as_slice() {
        [open, close] => Ok(Delimiters {
            open: open.chars().collect(),
            close: close.chars().collect(),
        }),
        _ => Err(refused(
            &format!("Invalid delimiter string: {definition}"),
            line,
        )),
    }
}

/// `text.trim()`.
fn java_trim(text: &str) -> &str {
    text.trim_matches(|ch| ch <= ' ')
}

fn refused(reason: &str, line: u32) -> String {
    at_line(reason, line)
}
