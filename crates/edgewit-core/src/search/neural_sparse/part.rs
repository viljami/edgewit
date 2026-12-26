//! One half of a query's words: the strongest, which a search finds documents by, or the others, which it scores the best
//! of them by. A processor of a search pipeline asks for them before the words are known.

use serde_json::{Map, Value, json};

use crate::{
    error::IndexError,
    json_tree::Node,
    prune::{Kind, Prune, Words},
};

/// Where a query says that it is one: a name that no user has a reason to give.
pub(super) const PARAM: &str = "_edgewit_part";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Strong,
    Weak,
}

impl Part {
    /// Has the query with `params` keep only this part of its words, as `prune` cuts them.
    pub fn put(self, prune: Prune, params: &mut Map<String, Value>) {
        let part = json!([prune.kind().name(), prune.ratio(), self == Self::Strong]);
        params.insert(PARAM.to_owned(), part);
    }

    /// Reads what [`Part::put`] wrote; `None` for anything else.
    pub(super) fn read(written: &Node) -> Option<(Self, Prune)> {
        let written = written.to_value();
        let [Value::String(kind), ratio, Value::Bool(is_strong)] = written.as_array()?.as_slice()
        else {
            return None;
        };
        let ratio: f32 = ratio.to_string().parse().ok()?;
        let prune = Prune::new(Kind::named(kind).ok()?, ratio).ok()?;
        Some((if *is_strong { Self::Strong } else { Self::Weak }, prune))
    }

    /// This part of `words`.
    ///
    /// # Errors
    ///
    /// A weight is not above 0.
    pub(super) fn of(self, prune: Prune, words: Words) -> Result<Words, IndexError> {
        let (strong, weak) = prune.split(words)?;
        Ok(match self {
            Self::Strong => strong,
            Self::Weak => weak,
        })
    }
}
