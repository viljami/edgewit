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
    SpecialToken { id: String },
    Sequence {},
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

impl Written {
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
