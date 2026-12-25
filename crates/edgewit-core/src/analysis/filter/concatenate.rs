//! `concatenate_graph`, after Lucene 10.6's `ConcatenateGraphFilter`: each way through the tokens of a text as one token.

mod automaton;
mod graph;

use automaton::Unclear;

use super::growth::Size;
use crate::{
    analysis::{
        params::{Params, not_supported},
        refusal::Refusal,
        token::{Reads, Token, Tokens},
    },
    error::{ErrorKind, IndexError},
};

/// What a state takes from the budget: its own memory, and that of the bytes that lead from it.
const STATE: usize = 128;

/// The settings of a `concatenate_graph`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Concatenate {
    /// The byte between two tokens.
    separator: Option<u8>,
    /// Whether a position without a token has a separator of its own.
    holes: bool,
    /// The most tokens that it makes; `None` for no limit.
    most: Option<usize>,
    /// What finding them may cost.
    effort: i64,
    /// The setting that both come from.
    expansions: i32,
}

impl Concatenate {
    /// # Errors
    ///
    /// OpenSearch's error for a separator of several characters or a limit of 0, and Edgewit's for a separator that
    /// OpenSearch writes as a broken character.
    pub fn define(params: &Params) -> Result<Self, Refusal> {
        let separator = params
            .string("token_separator")
            .unwrap_or_else(|| " ".to_owned());
        if separator.encode_utf16().count() > 1 {
            return Err(IndexError::illegal_argument(
                "token_separator must be either empty or a single character",
            )
            .into());
        }
        if !separator.is_ascii() {
            return Err(not_supported(
                &format!("token_separator [{separator}]"),
                "use an ASCII character",
            )
            .into());
        }
        let expansions = params.int("max_graph_expansions")?.unwrap_or(100);
        let most = usize::try_from(expansions).ok();
        if most == Some(0) || expansions < -1 {
            return Err(Refusal::on_use(format!(
                "limit must be -1 (which means no limit), or > 0; got: {expansions}"
            )));
        }
        Ok(Self {
            separator: separator.bytes().next(),
            holes: params.flag("preserve_position_increments", false)?,
            most,
            effort: i64::from(expansions) * 10,
            expansions,
        })
    }

    /// The most that it makes of `tokens`: with a limit, that many texts with every token twice as long and separated. The
    /// states between them count too.
    pub fn most(&self, tokens: Size) -> Size {
        let longest = tokens.bytes.saturating_add(tokens.count).saturating_mul(2);
        let count = self.most.unwrap_or(usize::MAX);
        let sets = usize::try_from(self.effort).unwrap_or(usize::MAX);
        let states = longest.saturating_add(sets).saturating_mul(STATE);
        Size {
            count,
            bytes: longest.saturating_mul(count).saturating_add(states),
            longest,
        }
    }

    pub fn apply(&self, tokens: &mut Tokens<'_>) {
        let (steps, after) = tokens.take();
        tokens.reads = Reads::End;
        tokens.flat = false;
        tokens.end = 0;
        if tokens.refused.is_some() {
            return;
        }
        if !tokens.budget.spend(graph::states(&steps, after) * STATE) {
            return;
        }
        let ways = graph::of(&steps, after, self.separator, self.holes);
        let ways = match ways.clear(self.effort, &mut tokens.budget) {
            Ok(ways) => ways,
            Err((_, Unclear::TooLong)) => return,
            Err((ways, Unclear::TooComplex)) => {
                let why = format!(
                    "Determinizing automaton with {} states and {} transitions would require more than {} effort.",
                    ways.states(),
                    ways.transitions(),
                    self.expansions
                );
                let why = IndexError::of(ErrorKind::TooComplexToDeterminizeException, why);
                tokens.refused = Some(why);
                return;
            }
        };
        let mut found = Vec::new();
        ways.each_text(|text| {
            let token = Token {
                text: String::from_utf8_lossy(text).into_owned(),
                end: tokens.end_offset,
                ..Token::default()
            };
            let fits = tokens.budget.spend(token.text.len());
            found.push((u32::from(found.is_empty()), token));
            fits && self.most.is_none_or(|most| found.len() < most)
        });
        tokens.put(found, 0);
    }
}
