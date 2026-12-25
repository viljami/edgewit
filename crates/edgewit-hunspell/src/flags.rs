//! Flags: the names of affix rules, and of what a word or an affix may do. A flag is a UTF-16 unit, however a dictionary
//! writes it.

use std::collections::HashMap;

use crate::{case::units, encoding::Charset, error::Error, lines};

pub type Flag = u16;

/// No flag has this number: a directive that a dictionary leaves out.
pub const UNSET: Flag = 0;

/// The flag of a word that is not in the dictionary, but in capitals: `Mcdonald` for `McDonald`.
pub const HIDDEN: char = '\u{FFE7}';

/// Numbers from here on are Hunspell's own.
const LIMIT: i32 = 65_510;

/// How a dictionary writes its flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Style {
    /// Each character is a flag.
    #[default]
    Letters,
    /// Each character is a flag, and in UTF-8 when the rest is in ISO 8859-1.
    Utf8,
    /// Two characters are a flag.
    Pairs,
    /// Numbers with commas between them.
    Numbers,
}

impl Style {
    /// The style that a `FLAG` line names.
    pub fn of(line: &str, charset: Charset) -> Result<Self, Error> {
        let words = lines::words(line);
        let [_, name] = words[..] else {
            return Err(Error::new(format!("Illegal FLAG specification: {line}")));
        };
        match name {
            "num" => Ok(Self::Numbers),
            "long" => Ok(Self::Pairs),
            "UTF-8" if charset == Charset::Latin1 => Ok(Self::Utf8),
            "UTF-8" => Ok(Self::Letters),
            _ => Err(Error::new(format!("Unknown flag type: {name}"))),
        }
    }

    pub fn all(self, text: &str) -> Result<Vec<Flag>, Error> {
        match self {
            Self::Letters => Ok(units(text)),
            Self::Utf8 => {
                let bytes: Vec<u8> = text
                    .chars()
                    .map(|letter| u8::try_from(letter).unwrap_or(b'?'))
                    .collect();
                Ok(units(&String::from_utf8_lossy(&bytes)))
            }
            Self::Pairs => units(text)
                .chunks_exact(2)
                .map(|pair| {
                    if pair.iter().any(|half| *half > 0xFF) {
                        return Err(Error::new(format!(
                            "Invalid flags (LONG flags must be double ASCII): {text}"
                        )));
                    }
                    Ok((pair[0] << 8) + pair[1])
                })
                .collect(),
            Self::Numbers => numbers(text),
        }
    }

    /// The first flag of `text`.
    pub fn one(self, text: &str) -> Result<Flag, Error> {
        self.all(text)?
            .first()
            .copied()
            .ok_or_else(|| Error::new(format!("expected a flag, got: {text}")))
    }
}

fn numbers(text: &str) -> Result<Vec<Flag>, Error> {
    text.split(',')
        .map(|number| {
            number
                .chars()
                .filter(char::is_ascii_digit)
                .collect::<String>()
        })
        .filter(|digits| !digits.is_empty())
        .map(|digits| {
            let number = lines::integer(&digits)?;
            Flag::try_from(number)
                .ok()
                .filter(|_| number < LIMIT)
                .ok_or_else(|| {
                    Error::new(format!(
                        "Num flags should be between 0 and {LIMIT}, found {number}"
                    ))
                })
        })
        .collect()
}

/// The number of a set of flags.
pub type SetId = u32;

/// The sets of flags that words and affixes have, each once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sets {
    list: Vec<Box<[Flag]>>,
    ids: HashMap<Box<[Flag]>, SetId>,
}

impl Default for Sets {
    fn default() -> Self {
        let none: Box<[Flag]> = Box::default();
        Self {
            list: vec![none.clone()],
            ids: HashMap::from([(none, 0)]),
        }
    }
}

impl Sets {
    pub fn add(&mut self, mut flags: Vec<Flag>) -> Result<SetId, Error> {
        flags.sort_unstable();
        let flags = flags.into_boxed_slice();
        if let Some(id) = self.ids.get(&flags) {
            return Ok(*id);
        }
        let id = SetId::try_from(self.list.len())
            .map_err(|_| Error::new("Too many different sets of flags"))?;
        self.list.push(flags.clone());
        self.ids.insert(flags, id);
        Ok(id)
    }

    pub fn has(&self, set: SetId, flag: Flag) -> bool {
        flag != UNSET
            && usize::try_from(set)
                .ok()
                .and_then(|set| self.list.get(set))
                .is_some_and(|flags| flags.binary_search(&flag).is_ok())
    }

    /// Forgets what only [`Sets::add`] needs.
    pub fn finish(&mut self) {
        self.ids = HashMap::new();
    }
}
