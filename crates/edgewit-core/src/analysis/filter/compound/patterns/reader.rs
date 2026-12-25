//! Reads a file of patterns, after Lucene 10.6's `PatternParser`: `classes` has the letters, such as `aA`, `exceptions` words
//! such as `ta-ble`, and `patterns` the patterns, each with spaces between them.

use std::mem::take;

use encoding_rs::{Encoding, UTF_8};
use roxmltree::{Document, Node, ParsingOptions};

use super::Patterns;
use crate::analysis::tokenizer::is_whitespace;

impl Patterns {
    /// The patterns of the file with these `bytes`; the reason when it is none.
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        let text = decode(bytes)?;
        check_doctype(&text)?;
        let options = ParsingOptions {
            allow_dtd: true,
            ..ParsingOptions::default()
        };
        let document = Document::parse_with_options(&text, options);
        let document = document.map_err(|error| error.to_string())?;
        let mut reader = Reader {
            patterns: Self::default(),
            list: List::None,
            word: String::new(),
            exception: Vec::new(),
            hyphen: '-',
        };
        reader.node(document.root_element());
        Ok(reader.patterns)
    }
}

/// The text of an XML file: in the encoding that it names, or UTF-8.
fn decode(bytes: &[u8]) -> Result<String, String> {
    let start = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]);
    let encoding = match label(&start) {
        Some(label) => Encoding::for_label(label.as_bytes())
            .ok_or_else(|| format!("unknown encoding {label}"))?,
        None => UTF_8,
    };
    let (text, encoding, wrong) = encoding.decode(bytes);
    if wrong {
        return Err(format!("not in {}", encoding.name()));
    }
    Ok(text.into_owned())
}

/// The encoding that the declaration at the `start` of a file names.
fn label(start: &str) -> Option<&str> {
    let declaration = start.strip_prefix("<?xml")?.split_once("?>")?.0;
    let value = declaration.split_once("encoding")?.1.trim_start();
    value.strip_prefix('=')?.split(['"', '\'']).nth(1)
}

/// Refuses a document type in another file than the `hyphenation.dtd` of Apache FOP, as Lucene does.
fn check_doctype(text: &str) -> Result<(), String> {
    let mut rest = text;
    loop {
        rest = rest.trim_start();
        let end = if rest.starts_with("<?") {
            "?>"
        } else if rest.starts_with("<!--") {
            "-->"
        } else {
            break;
        };
        rest = rest.split_once(end).map_or("", |(_, after)| after);
    }
    let Some(doctype) = rest.strip_prefix("<!DOCTYPE") else {
        return Ok(());
    };
    let doctype = doctype.split(['[', '>']).next().unwrap_or_default();
    let is_elsewhere = ["SYSTEM", "PUBLIC"]
        .iter()
        .any(|word| doctype.contains(word));
    let is_known =
        doctype.to_lowercase().contains("hyphenation.dtd") || doctype.contains("hyphenation-info");
    if is_elsewhere && !is_known {
        return Err(format!("unknown document type{}", doctype.trim_end()));
    }
    Ok(())
}

/// What the words are that come next.
#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    None,
    Letters,
    Exceptions,
    Patterns,
    /// Inside an exception.
    Hyphen,
}

struct Reader {
    patterns: Patterns,
    list: List,
    /// The word that has started.
    word: String,
    /// The parts of the exception that has started, and the letters between them.
    exception: Vec<Part>,
    hyphen: char,
}

enum Part {
    Text(String),
    /// With the letters that are there without a hyphen.
    Hyphen(String),
}

impl Reader {
    fn node(&mut self, element: Node<'_, '_>) {
        self.open(element);
        for child in element.children() {
            if child.is_element() {
                self.node(child);
            } else if let Some(text) = child.text().filter(|_| child.is_text()) {
                self.text(text);
            }
        }
        self.close();
    }

    fn open(&mut self, element: Node<'_, '_>) {
        match element.tag_name().name() {
            "hyphen-char" => {
                let mut value = element.attribute("value").unwrap_or_default().chars();
                if let (Some(hyphen), None) = (value.next(), value.next()) {
                    self.hyphen = hyphen;
                }
            }
            "classes" => self.list = List::Letters,
            "patterns" => self.list = List::Patterns,
            "exceptions" => {
                self.list = List::Exceptions;
                self.exception.clear();
            }
            "hyphen" => {
                if !self.word.is_empty() {
                    self.exception.push(Part::Text(take(&mut self.word)));
                }
                let letters = element.attribute("no").unwrap_or_default();
                self.exception.push(Part::Hyphen(letters.to_owned()));
                self.list = List::Hyphen;
            }
            _ => {}
        }
        self.word.clear();
    }

    fn close(&mut self) {
        if self.list == List::Hyphen {
            self.list = List::Exceptions;
            return;
        }
        if !self.word.is_empty() {
            self.end_word();
        }
        self.list = List::None;
    }

    fn text(&mut self, text: &str) {
        for c in text.chars() {
            if !is_whitespace(c) {
                self.word.push(c);
            } else if !self.word.is_empty() {
                self.end_word();
            }
        }
    }

    fn end_word(&mut self) {
        let word = take(&mut self.word);
        match self.list {
            List::Letters => {
                let letters: Vec<u16> = word.encode_utf16().collect();
                let same = letters.iter().map(|letter| (*letter, letters[0]));
                self.patterns.letters.extend(same);
            }
            List::Exceptions => {
                self.exception.push(Part::Text(word));
                self.end_exception();
            }
            List::Patterns => self.pattern(&word),
            List::None | List::Hyphen => {}
        }
    }

    fn end_exception(&mut self) {
        let mut word = Vec::new();
        let mut parts = Vec::new();
        for part in take(&mut self.exception) {
            match part {
                Part::Hyphen(letters) => word.extend(letters.encode_utf16()),
                Part::Text(text) => {
                    for part in text.split(self.hyphen) {
                        let before = word.len();
                        word.extend(part.encode_utf16());
                        parts.push(word.len() - before);
                    }
                }
            }
        }
        self.patterns.exceptions.insert(word, parts);
    }

    /// `word` without its digits, and the count before each letter and at the end.
    fn pattern(&mut self, word: &str) {
        let digit = |c: char| c.to_digit(10).and_then(|count| u8::try_from(count).ok());
        let letters: String = word.chars().filter(|c| digit(*c).is_none()).collect();
        let letters: Vec<u16> = letters.encode_utf16().collect();
        let mut counts = Vec::new();
        let mut rest = word.chars();
        // A count takes the letter after it along. A letter of two UTF-16 units needs no two counts: its class has only
        // the first one, so no word has it.
        while let Some(c) = rest.next() {
            match digit(c) {
                Some(count) => {
                    counts.push(count);
                    rest.next();
                }
                None => counts.push(0),
            }
        }
        self.patterns.longest = self.patterns.longest.max(letters.len());
        self.patterns.counts.insert(letters, counts);
    }
}
