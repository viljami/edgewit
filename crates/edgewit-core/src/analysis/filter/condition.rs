//! `condition`: filters for the words that a script takes (ADR 0494), Lucene's `ConditionalTokenFilter`.

use super::{Filter, predicate::Predicate};
use crate::analysis::token::{Step, Tokens};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Condition {
    pub(super) predicate: Predicate,
    pub(super) filters: Vec<Filter>,
}

/// What came of the words so far.
#[derive(Default)]
struct Made {
    steps: Vec<Step>,
    /// The positions of the words that the filters took out after the last one.
    gone: u32,
}

impl Condition {
    /// Runs each row of words that the script takes through the filters, as if it were a text of its own.
    pub(super) fn apply(&self, tokens: &mut Tokens<'_>) {
        let mut choice = self.predicate.of(tokens.text);
        let (steps, mut after) = tokens.take();
        let mut refused = tokens.refused.take();
        let mut made = Made::default();
        let mut row: Vec<Step> = Vec::new();
        let mut ended = false;
        for (step, token) in steps {
            let taken = choice.takes(&token);
            if matches!(taken, Ok(true)) {
                row.push((step, token));
                continue;
            }
            // The filters are through with the words before when the script gets to this one.
            ended = self.through(tokens, std::mem::take(&mut row), token.end, &mut made);
            if ended {
                break;
            }
            if let Err(why) = taken {
                refused = Some(why);
                break;
            }
            made.steps
                .push((step + std::mem::take(&mut made.gone), token));
        }
        if !row.is_empty() {
            let end_offset = tokens.end_offset;
            ended = self.through(tokens, row, end_offset, &mut made);
            // As in Lucene, the words that were gone from the end of the text before are not counted.
            after = 0;
        }
        if ended {
            after = 0;
        } else if tokens.refused.is_none() {
            tokens.refused = refused;
        }
        tokens.put(made.steps, after + made.gone);
    }

    /// Runs `row` through the filters, for which the text ends at `end_offset`. Whether nothing comes after it.
    fn through(
        &self,
        tokens: &mut Tokens<'_>,
        mut row: Vec<Step>,
        end_offset: usize,
        made: &mut Made,
    ) -> bool {
        let Some((first, _)) = row.first_mut() else {
            return false;
        };
        // Filters expect the first word of a text to be at a position of its own.
        let moved = u32::from(*first == 0);
        *first += moved;
        let mut alone = Tokens {
            text: tokens.text,
            list: Vec::new(),
            end: 0,
            end_offset,
            reads: tokens.reads,
            flat: tokens.flat,
            budget: tokens.budget.clone(),
            refused: None,
            cut: false,
        };
        alone.put(row, 0);
        for filter in &self.filters {
            filter.apply(&mut alone);
        }
        let (mut steps, gone) = alone.take();
        match steps.first_mut() {
            Some((first, _)) => {
                *first = first.saturating_sub(moved) + made.gone;
                made.gone = gone;
            }
            None => made.gone = (made.gone + gone).saturating_sub(moved),
        }
        made.steps.append(&mut steps);
        tokens.flat = alone.flat;
        tokens.budget = alone.budget;
        tokens.refused = alone.refused;
        tokens.cut |= alone.cut;
        if alone.cut {
            tokens.end_offset = alone.end_offset;
        }
        alone.cut || tokens.refused.is_some() || tokens.budget.is_spent()
    }
}
