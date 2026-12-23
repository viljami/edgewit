//! Well-known text (WKT), such as `POLYGON ((0 0, 10 0, 10 10, 0 0))`, as Java's `StreamTokenizer` splits it.

use std::{iter::Peekable, str::Chars};

use super::{Dialect, Geometry, Path, Place, json, query_json};
use crate::error::IndexError;

/// Reads a shape; `None` for an `EMPTY` one. The text of a document may go on after its shape, as in OpenSearch.
///
/// # Errors
///
/// OpenSearch's for the first word that does not fit.
pub(super) fn read(text: &str, dialect: Dialect) -> Result<Option<Geometry>, IndexError> {
    let mut words = Words::of(text);
    let shape = shape(&mut words, dialect)?;
    match (dialect, words.next()) {
        (Dialect::Field(_), _) | (_, Token::End) => Ok(shape),
        (Dialect::Query, extra) => Err(IndexError::parse(format!(
            "expected end of WKT string but found additional text: {extra}"
        ))),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Word(String),
    Other(char),
    End,
}

impl std::fmt::Display for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Word(word) => f.write_str(word),
            Self::Other(sign) => write!(f, "'{sign}'"),
            Self::End => f.write_str("END-OF-STREAM"),
        }
    }
}

struct Words<'a>(Peekable<Chars<'a>>);

impl<'a> Words<'a> {
    fn of(text: &'a str) -> Self {
        Self(text.chars().peekable())
    }

    fn skip_blank(&mut self) {
        while let Some(&sign) = self.0.peek() {
            if sign == '#' {
                while self.0.next_if(|&sign| sign != '\n').is_some() {}
            } else if sign <= ' ' {
                self.0.next();
            } else {
                return;
            }
        }
    }

    fn next(&mut self) -> Token {
        self.skip_blank();
        let mut word = String::new();
        while let Some(sign) = self.0.next_if(|&sign| in_word(sign)) {
            word.push(sign);
        }
        if word.is_empty() {
            self.0.next().map_or(Token::End, Token::Other)
        } else {
            Token::Word(word)
        }
    }

    fn is_word_next(&mut self) -> bool {
        self.skip_blank();
        self.0.peek().is_some_and(|&sign| in_word(sign))
    }

    /// The next word or sign, which must be a word, `(`, `)` or `,`.
    fn expect_word(&mut self) -> Result<Token, IndexError> {
        match self.next() {
            token @ (Token::Word(_) | Token::Other('(' | ')' | ',')) => Ok(token),
            token => Err(expected("word", &token)),
        }
    }

    /// The next sign, one of `signs`, which `name` lists.
    fn sign(&mut self, signs: &[char], name: &str) -> Result<char, IndexError> {
        match self.expect_word()? {
            Token::Other(sign) if signs.contains(&sign) => Ok(sign),
            token => Err(expected(name, &token)),
        }
    }

    /// Whether `EMPTY` comes instead of `(`.
    fn is_empty(&mut self) -> Result<bool, IndexError> {
        match self.expect_word()? {
            Token::Word(word) if word.eq_ignore_ascii_case("empty") => Ok(true),
            Token::Other('(') => Ok(false),
            token => Err(expected("EMPTY or (", &token)),
        }
    }

    fn number(&mut self) -> Result<f64, IndexError> {
        match self.next() {
            Token::Word(word) if word.eq_ignore_ascii_case("nan") => Ok(f64::NAN),
            Token::Word(word) => crate::java_number::parse_double(&word)
                .ok_or_else(|| IndexError::parse(format!("invalid number found: {word}"))),
            token => Err(expected("number", &token)),
        }
    }

    fn place(&mut self) -> Result<Place, IndexError> {
        let (x, y) = (self.number()?, self.number()?);
        let z = self.is_word_next().then(|| self.number()).transpose()?;
        Ok(Place { x, y, z })
    }

    /// What `read` finds, once and after every comma, up to the closing bracket.
    fn list<T>(
        &mut self,
        mut read: impl FnMut(&mut Self) -> Result<T, IndexError>,
    ) -> Result<Vec<T>, IndexError> {
        let mut items = vec![read(self)?];
        while self.sign(&[',', ')'], ", or )")? == ',' {
            items.push(read(self)?);
        }
        Ok(items)
    }

    fn close(&mut self) -> Result<(), IndexError> {
        self.sign(&[')'], ")").map(drop)
    }
}

fn in_word(sign: char) -> bool {
    sign.is_ascii_alphanumeric()
        || matches!(sign, '-' | '+' | '.')
        || ('\u{A0}'..='\u{FF}').contains(&sign)
}

fn expected(what: &str, found: &Token) -> IndexError {
    IndexError::parse(format!("expected {what} but found: {found}"))
}

fn shape(words: &mut Words<'_>, dialect: Dialect) -> Result<Option<Geometry>, IndexError> {
    let kind = match words.expect_word()? {
        Token::Word(word) => word,
        Token::Other(sign) => sign.to_string(),
        Token::End => String::new(),
    };
    let kind = match dialect {
        Dialect::Field(_) => kind.to_lowercase(),
        Dialect::Query => query_json::known(&kind)?,
    };
    let is_query = dialect == Dialect::Query;
    match kind.as_str() {
        "point" | "multipoint" | "linestring" | "multilinestring" | "polygon" | "multipolygon"
        | "bbox" | "geometrycollection" => {}
        "envelope" if is_query => {}
        "circle" if !is_query => {}
        _ => {
            return Err(IndexError::illegal_argument(format!(
                "Unknown geometry type: {kind}"
            )));
        }
    }
    if words.is_empty()? {
        return Ok(match (kind.as_str(), dialect) {
            // An empty point is one at 0, 0 in the index of OpenSearch.
            ("point", Dialect::Field(_)) => Some(Geometry::Point(Place {
                x: 0.0,
                y: 0.0,
                z: None,
            })),
            ("multipoint", Dialect::Query) => Some(Geometry::MultiPoint(Vec::new())),
            ("multilinestring", Dialect::Query) => Some(Geometry::MultiLine(Vec::new())),
            _ => None,
        });
    }
    Ok(Some(match kind.as_str() {
        "point" => {
            let place = words.place()?;
            words.close()?;
            Geometry::Point(place)
        }
        "multipoint" => Geometry::MultiPoint(words.list(|words| bracketed(words, is_query))?),
        "linestring" => Geometry::Line(line(words, is_query)?),
        "multilinestring" => Geometry::MultiLine(words.list(|words| {
            open(words, is_query)?;
            line(words, is_query)
        })?),
        "polygon" => Geometry::Polygon(polygon(words, dialect)?),
        "multipolygon" => Geometry::MultiPolygon(words.list(|words| {
            open(words, is_query)?;
            polygon(words, dialect)
        })?),
        "geometrycollection" => {
            let shapes = words.list(|words| shape(words, dialect))?;
            Geometry::Collection(shapes.into_iter().flatten().collect())
        }
        "circle" => {
            let (x, y, metres) = (words.number()?, words.number()?, words.number()?);
            words.close()?;
            Geometry::Circle {
                centre: Place { x, y, z: None },
                metres,
            }
        }
        _ => envelope(words)?,
    }))
}

/// A `(` before an inner list, which only a query may leave `EMPTY`.
fn open(words: &mut Words<'_>, is_query: bool) -> Result<(), IndexError> {
    if !is_query {
        return words.sign(&['('], "(").map(drop);
    }
    if words.is_empty()? {
        return Err(IndexError::illegal_argument(
            "a part of a shape must not be EMPTY",
        ));
    }
    Ok(())
}

/// A place, which in the lists of a query may stand in brackets of its own.
fn bracketed(words: &mut Words<'_>, is_query: bool) -> Result<Place, IndexError> {
    if is_query && !words.is_word_next() {
        words.sign(&['('], "(")?;
        let place = words.place()?;
        words.close()?;
        return Ok(place);
    }
    words.place()
}

fn line(words: &mut Words<'_>, is_query: bool) -> Result<Path, IndexError> {
    let path = path(words, is_query)?;
    match path.len() {
        0 | 1 if is_query => Err(IndexError::illegal_argument(query_json::too_short(
            path.len(),
        ))),
        0 | 1 => Err(IndexError::illegal_argument(
            "at least two points in the line is required",
        )),
        _ => Ok(path),
    }
}

/// The places of a line or a ring, all with a height or all without.
fn path(words: &mut Words<'_>, is_query: bool) -> Result<Path, IndexError> {
    let path = words.list(|words| bracketed(words, is_query))?;
    let heights = path.iter().filter(|place| place.z.is_some()).count();
    if heights != 0 && heights != path.len() {
        return Err(IndexError::parse(if is_query {
            "coordinate dimensions do not match"
        } else {
            "coordinate dimensions do not match: ')'"
        }));
    }
    Ok(path)
}

fn polygon(words: &mut Words<'_>, dialect: Dialect) -> Result<Vec<Path>, IndexError> {
    let is_query = dialect == Dialect::Query;
    let rings = words.list(|words| {
        open(words, is_query)?;
        let mut ring = path(words, is_query)?;
        match dialect {
            Dialect::Field(how) => json::closed(&mut ring, how.coerce)?,
            Dialect::Query if ring.len() < 4 => {
                return Err(IndexError::parse(format!(
                    "invalid number of points in LinearRing (found [{}] - must be >= 4)",
                    ring.len()
                )));
            }
            Dialect::Query => query_json::is_closed(&ring)?,
        }
        Ok(ring)
    })?;
    json::long_enough(&rings)?;
    Ok(rings)
}

/// `(west, east, north, south)`, after the bracket.
fn envelope(words: &mut Words<'_>) -> Result<Geometry, IndexError> {
    let west = words.number()?;
    let mut next = || {
        words.sign(&[','], ",")?;
        words.number()
    };
    let (east, north, south) = (next()?, next()?, next()?);
    words.close()?;
    json::envelope(west, east, north, south)
}
