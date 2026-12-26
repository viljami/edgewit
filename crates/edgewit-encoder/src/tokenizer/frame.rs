//! The marks around a text, such as `[CLS]` before and `[SEP]` after it.

use std::collections::HashMap;

use serde::Deserialize;

/// How `tokenizer.json` writes it.
#[derive(Debug, Deserialize)]
#[serde(tag = "type")]
pub enum Written {
    BertProcessing {
        sep: (String, u32),
        cls: (String, u32),
    },
    RobertaProcessing {
        sep: (String, u32),
        cls: (String, u32),
    },
    TemplateProcessing {
        single: Vec<Item>,
        #[serde(default)]
        pair: Vec<Item>,
        special_tokens: HashMap<String, Special>,
    },
    Sequence {
        processors: Vec<Written>,
    },
    /// It moves the places of words, which nobody asks for here.
    ByteLevel {},
}

/// A part of a template.
#[derive(Debug, Deserialize)]
pub enum Item {
    SpecialToken {
        id: String,
    },
    Sequence {
        #[serde(default)]
        type_id: usize,
    },
}

/// What a mark is written as.
#[derive(Debug, Deserialize)]
pub struct Special {
    ids: Vec<u32>,
}

/// What goes before and after a text.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Frame {
    pub before: Vec<u32>,
    pub after: Vec<u32>,
}

/// What goes around two texts. The first has the marks before a single one too.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Pair {
    pub between: Vec<u32>,
    pub after: Vec<u32>,
    /// What the second text and the marks after it are to the model: another kind of text, or the same.
    pub kind: usize,
}

impl Written {
    /// The marks around two texts; `None` when the model takes one.
    #[must_use]
    pub fn pair(&self) -> Option<Pair> {
        match self {
            Self::BertProcessing { sep, .. } => Some(Pair {
                between: vec![sep.1],
                after: vec![sep.1],
                kind: 1,
            }),
            Self::RobertaProcessing { sep, .. } => Some(Pair {
                between: vec![sep.1, sep.1],
                after: vec![sep.1],
                kind: 0,
            }),
            Self::TemplateProcessing {
                pair,
                special_tokens,
                ..
            } => {
                let mut texts = 0;
                let mut found = Pair::default();
                for item in pair {
                    match item {
                        Item::Sequence { type_id } => {
                            texts += 1;
                            found.kind = *type_id;
                        }
                        Item::SpecialToken { id } => {
                            let ids = special_tokens.get(id).map(|mark| mark.ids.as_slice());
                            let side = match texts {
                                0 => continue,
                                1 => &mut found.between,
                                _ => &mut found.after,
                            };
                            side.extend(ids.unwrap_or_default());
                        }
                    }
                }
                (texts == 2).then_some(found)
            }
            Self::Sequence { processors } => processors.iter().find_map(Self::pair),
            Self::ByteLevel {} => None,
        }
    }

    /// The marks around a single text.
    #[must_use]
    pub fn read(self) -> Frame {
        match self {
            Self::BertProcessing { sep, cls } | Self::RobertaProcessing { sep, cls } => Frame {
                before: vec![cls.1],
                after: vec![sep.1],
            },
            Self::TemplateProcessing {
                single,
                special_tokens,
                ..
            } => {
                let mut frame = Frame::default();
                let mut is_after = false;
                for item in single {
                    let Item::SpecialToken { id } = item else {
                        is_after = true;
                        continue;
                    };
                    let ids = special_tokens.get(&id).map(|mark| mark.ids.as_slice());
                    let side = if is_after {
                        &mut frame.after
                    } else {
                        &mut frame.before
                    };
                    side.extend(ids.unwrap_or_default());
                }
                frame
            }
            Self::Sequence { processors } => {
                let mut frame = Frame::default();
                for inner in processors.into_iter().map(Self::read) {
                    frame.before.splice(0..0, inner.before);
                    frame.after.extend(inner.after);
                }
                frame
            }
            Self::ByteLevel {} => Frame::default(),
        }
    }
}

#[cfg(test)]
mod tests;
