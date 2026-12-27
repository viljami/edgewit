//! How `text_chunking` cuts a text: after a number of words (`fixed_token_length`) or of characters
//! (`fixed_char_length`), or after each `delimiter`. Nothing of a text is lost, but for one without any word.

use serde_json::{Map, Value};

use crate::{
    analysis::{budget::Budget, tokenizer::Tokenizer},
    error::{ErrorKind, IndexError},
    ingest::java,
};

const LIMIT: &str = "max_chunk_limit";

/// The parts of one document, when nothing else is said.
const DEFAULT_LIMIT: i32 = 100;

/// The [`LIMIT`] that is none.
const NO_LIMIT: i32 = -1;

/// The tokenizers that make words, in the order in which OpenSearch names them.
const TOKENIZERS: [&str; 7] = [
    "classic",
    "standard",
    "lowercase",
    "uax_url_email",
    "letter",
    "thai",
    "whitespace",
];

#[derive(Debug)]
enum Algorithm {
    Words {
        name: String,
        tokenizer: Tokenizer,
        size: usize,
        /// From the start of a part to that of the next.
        step: usize,
    },
    /// In UTF-16 units, as Java counts them.
    Characters {
        size: usize,
        step: usize,
    },
    Delimiter(String),
}

/// An algorithm with its parameters.
#[derive(Debug)]
pub struct Chunker {
    algorithm: Algorithm,
    /// The most parts of a document.
    most: Option<usize>,
}

/// How many parts a document may still be cut into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limit {
    most: Option<usize>,
    /// The texts that are still to be cut, which get at least one part each.
    texts: usize,
    /// The most words of a text.
    tokens: usize,
}

impl Limit {
    /// Whether a text with `parts` gets only one more.
    fn is_reached(&self, parts: usize) -> bool {
        self.most.is_some_and(|most| parts + self.texts >= most)
    }
}

impl Chunker {
    /// Reads the option `algorithm`: the name of one, and its parameters.
    ///
    /// # Errors
    ///
    /// OpenSearch's reason for an algorithm it does not have, or a parameter it refuses.
    pub fn parse(algorithm: &Map<String, Value>) -> Result<Self, String> {
        if algorithm.len() > 1 {
            return Err(
                "Unable to create text_chunking processor as [algorithm] contains multiple algorithms"
                    .to_owned(),
            );
        }
        let none = Map::new();
        let (name, parameters) = match algorithm.iter().next() {
            None => ("fixed_token_length", &none),
            Some((name, Value::Object(parameters))) => (name.as_str(), parameters),
            Some((name, _)) => {
                return Err(format!(
                    "Unable to create text_chunking processor as parameters for [{name}] algorithm must be an object"
                ));
            }
        };
        if !["fixed_token_length", "delimiter", "fixed_char_length"].contains(&name) {
            return Err(format!(
                "Chunking algorithm [{name}] is not supported. Supported chunking algorithms are [fixed_token_length, \
                 delimiter, fixed_char_length]"
            ));
        }
        let most = integer(parameters, LIMIT, DEFAULT_LIMIT)?;
        if most <= 0 && most != NO_LIMIT {
            return Err(format!(
                "Parameter [{LIMIT}] must be positive or {NO_LIMIT} to disable this parameter"
            ));
        }
        let algorithm = match name {
            "delimiter" => Algorithm::Delimiter(text(parameters, "delimiter", "\n\n")?),
            "fixed_char_length" => {
                let size = positive(parameters, "char_limit", 2048)?;
                let step = size - overlap(parameters, size, true)?;
                Algorithm::Characters { size, step }
            }
            _ => {
                let size = positive(parameters, "token_limit", 384)?;
                let name = text(parameters, "tokenizer", "standard")?;
                let step = size - overlap(parameters, size, false)?;
                let known = TOKENIZERS.contains(&name.as_str());
                let tokenizer = Tokenizer::named(&name).ok().flatten().filter(|_| known);
                let tokenizer = tokenizer.ok_or_else(|| {
                    format!(
                        "Tokenizer [{name}] is not supported for [fixed_token_length] algorithm. Supported tokenizers \
                         are [{}]",
                        TOKENIZERS.join(", ")
                    )
                })?;
                Algorithm::Words {
                    name,
                    tokenizer,
                    size,
                    step,
                }
            }
        };
        Ok(Self {
            algorithm,
            most: usize::try_from(most).ok(),
        })
    }

    /// What a document with `texts`, of at most `tokens` words each, may be cut into.
    #[must_use]
    pub fn limit(&self, texts: usize, tokens: usize) -> Limit {
        Limit {
            most: self.most,
            texts,
            tokens,
        }
    }

    /// Adds the parts of `text` to `parts`, and takes them from `limit`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_state_exception` for a text with too many words.
    pub fn cut(
        &self,
        text: &str,
        limit: &mut Limit,
        parts: &mut Vec<String>,
    ) -> Result<(), IndexError> {
        if text.is_empty() {
            return Ok(());
        }
        let before = parts.len();
        match &self.algorithm {
            Algorithm::Delimiter(delimiter) => by_delimiter(text, delimiter, limit, parts),
            Algorithm::Characters { size, step } => {
                by_characters(text, (*size, *step), limit, parts);
            }
            Algorithm::Words {
                name,
                tokenizer,
                size,
                step,
            } => {
                let words = tokenizer.tokenize(text, &mut Budget::default());
                if words.len() > limit.tokens {
                    return Err(too_many(name, limit.tokens));
                }
                let starts: Vec<usize> = words.iter().map(|word| word.start).collect();
                by_words(text, &starts, (*size, *step), limit, parts);
            }
        }
        limit.texts = limit.texts.saturating_sub(1);
        let made = parts.len() - before;
        limit.most = limit.most.map(|most| most.saturating_sub(made));
        Ok(())
    }
}

fn too_many(tokenizer: &str, most: usize) -> IndexError {
    IndexError::of(
        ErrorKind::IllegalStateException,
        format!(
            "analyzer {tokenizer} throws exception: The number of tokens produced by calling _analyze has exceeded the \
             allowed maximum of [{most}]. This limit can be set by changing the [index.analyze.max_token_count] index \
             level setting."
        ),
    )
}

fn by_delimiter(text: &str, delimiter: &str, limit: &Limit, parts: &mut Vec<String>) {
    let mut start = 0;
    let mut made = 0;
    while let Some(at) = text[start..].find(delimiter) {
        if limit.is_reached(made) {
            break;
        }
        let end = start + at + delimiter.len();
        parts.push(text[start..end].to_owned());
        made += 1;
        start = end;
    }
    if start < text.len() {
        parts.push(text[start..].to_owned());
    }
}

fn by_characters(text: &str, (size, step): (usize, usize), limit: &Limit, parts: &mut Vec<String>) {
    let mut rest = text;
    let mut made = 0;
    loop {
        let end = after(rest, size).filter(|_| !limit.is_reached(made));
        let Some(end) = end else {
            parts.push(rest.to_owned());
            return;
        };
        parts.push(rest[..end].to_owned());
        made += 1;
        rest = &rest[after(rest, step).unwrap_or(end)..];
    }
}

/// Where `text` goes on after `units` of UTF-16, or before a character that is only partly in them; `None` when it ends
/// there.
fn after(text: &str, units: usize) -> Option<usize> {
    let mut left = units;
    for (at, character) in text.char_indices() {
        match left.checked_sub(character.len_utf16()) {
            Some(less) => left = less,
            // One character is always in.
            None if at == 0 => return Some(character.len_utf8()).filter(|at| *at < text.len()),
            None => return Some(at),
        }
    }
    None
}

/// Cuts `text`, whose words start at `starts`.
fn by_words(
    text: &str,
    starts: &[usize],
    (size, step): (usize, usize),
    limit: &Limit,
    parts: &mut Vec<String>,
) {
    let mut first = 0;
    let mut made = 0;
    while let Some(&start) = starts.get(first) {
        // What is before the first word is in the first part.
        let start = if first == 0 { 0 } else { start };
        let end = starts.get(first.saturating_add(size)).copied();
        let Some(end) = end.filter(|_| !limit.is_reached(made)) else {
            parts.push(text[start..].to_owned());
            return;
        };
        parts.push(text[start..end].to_owned());
        made += 1;
        first += step;
    }
}

fn integer(parameters: &Map<String, Value>, name: &str, default: i32) -> Result<i32, String> {
    match parameters.get(name) {
        None => Ok(default),
        Some(value) => java::to_string(value)
            .parse()
            .map_err(|_| format!("Parameter [{name}] must be of java.lang.Integer type")),
    }
}

fn positive(parameters: &Map<String, Value>, name: &str, default: i32) -> Result<usize, String> {
    let size = usize::try_from(integer(parameters, name, default)?).ok();
    size.filter(|size| *size > 0)
        .ok_or_else(|| format!("Parameter [{name}] must be positive."))
}

fn text(parameters: &Map<String, Value>, name: &str, default: &str) -> Result<String, String> {
    match parameters.get(name) {
        None => Ok(default.to_owned()),
        Some(Value::String(text)) if text.is_empty() => {
            Err(format!("Parameter [{name}] should not be empty."))
        }
        Some(Value::String(text)) => Ok(text.clone()),
        Some(_) => Err(format!(
            "Parameter [{name}] must be of java.lang.String type"
        )),
    }
}

/// How much of a part of `size` is in the next one too: at most half of it. An error `shows` the rate.
fn overlap(parameters: &Map<String, Value>, size: usize, shows: bool) -> Result<usize, String> {
    const NAME: &str = "overlap_rate";
    let rate = match parameters.get(NAME) {
        None => 0.0,
        Some(value) => java::to_string(value)
            .trim()
            .parse::<f64>()
            .map_err(|_| format!("Parameter [{NAME}] must be of java.lang.Double type"))?,
    };
    if !(0.0..=0.5).contains(&rate) {
        let mut reason = format!("Parameter [{NAME}] must be between 0.0 and 0.5");
        if shows {
            reason = format!("{reason}, but was {}", java::double_string(rate));
        }
        return Err(reason);
    }
    let size = u32::try_from(size).unwrap_or(u32::MAX);
    let shared = (f64::from(size) * rate).floor();
    Ok(format!("{shared:.0}").parse().unwrap_or(0))
}

#[cfg(test)]
mod tests;
