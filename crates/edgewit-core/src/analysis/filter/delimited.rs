//! `delimited_payload` and `delimited_term_freq`, after Lucene 10.6: what stands after a delimiter in a token is no text, but
//! bytes that the index keeps with the word, or how often it counts it.
//! <https://docs.opensearch.org/3.10/analyzers/token-filters/delimited-payload/>

use crate::{
    analysis::{params::Params, refusal::Refusal, token::Tokens},
    error::{ErrorKind, IndexError},
    java_number,
};

/// What the text after the delimiter is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Meaning {
    Payload(Encoding),
    Frequency,
}

/// The bytes of a payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    /// Those of a number, the high one first.
    Float,
    Int,
    /// Those of the text itself.
    Identity,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delimited {
    delimiter: char,
    meaning: Meaning,
}

impl Delimited {
    /// # Errors
    ///
    /// Edgewit's `illegal_argument_exception` for an empty delimiter, with which OpenSearch fails, and for one that Java has as
    /// two characters, of which it takes half.
    pub fn payload(params: &Params) -> Result<Self, Refusal> {
        let given = params.string("delimiter");
        let first = given.as_deref().map_or(Some('|'), |it| it.chars().next());
        Ok(Self {
            delimiter: first
                .filter(|first| first.len_utf16() == 1)
                .ok_or_else(|| not_one(&given.unwrap_or_default()))?,
            meaning: Meaning::Payload(match params.string("encoding").as_deref() {
                Some("int") => Encoding::Int,
                Some("identity") => Encoding::Identity,
                _ => Encoding::Float,
            }),
        })
    }

    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a delimiter that is not one character.
    pub fn frequency(params: &Params) -> Result<Self, Refusal> {
        let given = params.string("delimiter").unwrap_or_else(|| "|".to_owned());
        let mut chars = given.chars();
        let (Some(delimiter), None) = (chars.next().filter(|c| c.len_utf16() == 1), chars.next())
        else {
            return Err(not_one(&given).into());
        };
        Ok(Self {
            delimiter,
            meaning: Meaning::Frequency,
        })
    }

    #[must_use]
    pub fn meaning(&self) -> Meaning {
        self.meaning
    }

    pub fn apply(&self, tokens: &mut Tokens<'_>) {
        for at in 0..tokens.list.len() {
            let token = &mut tokens.list[at];
            let end = token.text.find(self.delimiter);
            let after = end.map(|end| token.text[end + self.delimiter.len_utf8()..].to_owned());
            token.text.truncate(end.unwrap_or(token.text.len()));
            let read = match (self.meaning, after) {
                (Meaning::Frequency, None) => Ok(()),
                (Meaning::Frequency, Some(after)) => {
                    frequency(&after).map(|count| token.frequency = count)
                }
                (Meaning::Payload(_), None) => {
                    token.payload = None;
                    Ok(())
                }
                (Meaning::Payload(encoding), Some(after)) => {
                    bytes(encoding, after).map(|bytes| token.payload = Some(bytes.into()))
                }
            };
            if let Err(refused) = read {
                tokens.list.truncate(at);
                tokens.refused = Some(refused);
                return;
            }
        }
    }
}

fn bytes(encoding: Encoding, text: String) -> Result<Vec<u8>, IndexError> {
    Ok(match encoding {
        Encoding::Int => int(&text)?.to_be_bytes().to_vec(),
        Encoding::Identity => text.into_bytes(),
        Encoding::Float => java_number::parse_float(&text)
            .ok_or_else(|| java_number::refusal(&text))?
            .to_be_bytes()
            .to_vec(),
    })
}

fn not_one(given: &str) -> IndexError {
    IndexError::illegal_argument(format!(
        "Setting [delimiter] must be a single, non-null character. [{given}] was provided."
    ))
}

fn frequency(text: &str) -> Result<u32, IndexError> {
    let count = int(text)?;
    u32::try_from(count)
        .ok()
        .filter(|count| *count > 0)
        .ok_or_else(|| {
            IndexError::illegal_argument(format!(
                "Term frequency must be 1 or greater; got {count}"
            ))
        })
}

/// `text` as Lucene's `ArrayUtil.parseInt` reads it: an optional minus and digits.
fn int(text: &str) -> Result<i32, IndexError> {
    let why = match text {
        "" => "chars length is 0",
        "-" => "can't convert to an int",
        _ if text.starts_with('+') => "Unable to parse",
        _ => match text.parse() {
            Ok(number) => return Ok(number),
            Err(_) => "Unable to parse",
        },
    };
    Err(IndexError::of(ErrorKind::NumberFormatException, why))
}
